//! Dev Mode's compare view: a frame or section as it was when it was marked ready for dev, or in
//! a saved version picked at the bottom, next to how it is now (side by side, or one over the
//! other with a slider), the changed layers outlined, and the list of what changed
//! (`dev.compare`).
//!
//! Ported from figcraft's `ui-egui/src/panels/dev_compare.rs`, which is the specification: the
//! same two modes, the same split, the same version fallback, the same message for every state
//! that has nothing to draw, the same outlined layers on the old and the new side, the same list
//! summary, rows and property lines, and the same footer.
//!
//! # Where this differs from figcraft, and why
//!
//! - **It is a full-window view, not a floating 1120×700 window.** GPUI has no window-in-window,
//!   and a full-window surface is what the rest of Spool's modal surfaces are. The list keeps its
//!   width and the bars keep their height; the panel takes the window.
//! - **The thumbnail is the document rendered by the engine.** figcraft renders through its
//!   assets texture; here the layer is rendered with `figcraft_render::render_node_at` at the
//!   texture's longest side and uploaded as one `RenderImage`, kept in the cache per document
//!   version. The checkerboard behind transparent pixels is not drawn.
//! - **The images area is one canvas.** GPUI lays out after it renders, so the fit, the boxes and
//!   the slider are computed in the canvas's prepaint from its real bounds, as the reference
//!   computes them from its rect. The rest of the view is ordinary elements.
//! - **The slider uses window coordinates.** The view fills the window, so the pointer's window
//!   position is the view's own position; dragging is tracked with mouse down/move/up instead of
//!   egui's click-and-drag response.
//! - **No hover tooltips, no accessibility tabs.** GPUI's tooltip and accessibility layers are
//!   the host's; the rows keep their hover highlight and the mode switch keeps its selected
//!   state. There is no translation system here: the English strings are the reference's.
//! - **No per-frame `open` flag.** Whether the view is mounted is the host's state; Close and
//!   Resolve leave through [`CompareAction`], and the host unmounts it.
//!
//! Everything else is the reference's logic, line for line: the cache keyed on the document
//! pointer and the version, the newest-first version list and its fallback, the old side
//! outlining removals and the new side additions and changes, the fit capped at 200%, the
//! summary's three counts and the truncated note.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::{DevStatus, Document, NodeId};
use figcraft_engine::devcompare::{self, ChangeKind, Comparison, LayerChange};
use figcraft_engine::Session;
use gpui::{
    canvas, div, point, prelude::*, px, rgb, rgba, size, AnyElement, App, BorderStyle, Bounds,
    Context, Corners, Div, Edges, FontWeight, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, ShapedLine, SharedString, TextAlign, TextRun, Window,
};
use serde_json::Value;

use crate::engine::panel_versions::ago_long;
use crate::theme;

/// Width of the list of changes.
pub const LIST_W: f32 = 330.0;
/// Height of the header and footer rows.
pub const BAR_H: f32 = 48.0;
/// Most texture pixels on an image's longer side.
const TEXTURE_SIDE: f32 = 1400.0;

/// The colour a changed layer is marked with: figcraft's `DEV_CHANGED`.
pub const DEV_CHANGED: u32 = 0xd97a06;
/// The colour an added layer is marked with: figcraft's success green.
pub const DEV_ADDED: u32 = 0x2f9e44;
/// The colour a removed layer is marked with: figcraft's danger red.
pub const DEV_REMOVED: u32 = 0xe03131;

/// How the two versions are shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// The two versions next to each other.
    #[default]
    SideBySide,
    /// The new version over the old one, the old one showing left of a slider.
    Overlay,
}

impl Mode {
    /// The mode's label, as the switch shows it.
    pub fn label(self) -> &'static str {
        match self {
            Self::SideBySide => "Side by side",
            Self::Overlay => "Overlay",
        }
    }
}

/// The open compare view.
pub struct CompareView {
    /// The layer compared.
    pub id: NodeId,
    /// How the two versions are shown.
    pub mode: Mode,
    /// Where the overlay slider is (0 = all new, 1 = all old).
    pub split: f32,
    /// The saved version compared with (its id); `None`: the snapshot from when it was marked
    /// ready for dev.
    pub version: Option<String>,
    /// The change row under the pointer (its layer is highlighted).
    hovered: Option<NodeId>,
    /// Whether the version picker is open.
    menu_open: bool,
    /// Whether the overlay slider is being dragged.
    dragging: bool,
    /// What the view shows, for one version of the document and one "before".
    cache: Option<Cached>,
    /// The saved versions, newest first.
    versions: Vec<VersionRow>,
    /// Whether the layer is ready for dev.
    ready: bool,
    /// The name of the version compared with, when one is picked.
    version_name: Option<String>,
}

impl CompareView {
    /// The view for `id`, comparing with `version` (`None`: the ready-for-dev snapshot).
    pub fn new(id: NodeId, version: Option<String>) -> Self {
        Self {
            id,
            mode: Mode::default(),
            split: 0.5,
            version,
            hovered: None,
            menu_open: false,
            dragging: false,
            cache: None,
            versions: Vec::new(),
            ready: false,
            version_name: None,
        }
    }

    /// The view `dev.compare {show}` (or `ui.set`) asks for: `data` holds the layer's `id` and
    /// the `version` to compare with.
    pub fn requested(data: &Value) -> Option<Self> {
        let id = data.get("id").and_then(figcraft_engine::params::id_of)?;
        Some(Self::new(
            id,
            data.get("version")
                .and_then(Value::as_str)
                .map(str::to_owned),
        ))
    }

    /// Read the document, the versions and the comparison, and cache what the view shows.
    ///
    /// Returns whether there is something to show: a layer that isn't ready for dev and has no
    /// saved version has nothing to compare with.
    pub fn prepare(&mut self, session: &Session) -> bool {
        let Ok(ds) = session.ds() else {
            return false;
        };
        let doc = ds.doc.clone();
        let Some(node) = doc.node(self.id) else {
            return false;
        };
        self.ready = node.dev_status == DevStatus::ReadyForDev;
        // Newest first.
        self.versions = ds
            .versions
            .iter()
            .rev()
            .map(|v| (v.id.clone(), v.name.clone(), v.time))
            .collect();
        self.version = pick_version(self.ready, &self.versions, self.version.as_deref());
        if self.version.is_none() && !self.ready {
            return false;
        }
        let stale = self
            .cache
            .as_ref()
            .is_none_or(|c| !Arc::ptr_eq(&c.doc, &doc) || c.version != self.version);
        if stale {
            // The version's document is read once per version picked.
            let kept = self
                .cache
                .take()
                .filter(|c| c.version == self.version)
                .and_then(|c| c.version_doc);
            let version_doc = match &self.version {
                Some(v) => kept.or_else(|| {
                    ds.versions
                        .iter()
                        .find(|x| x.id == *v)
                        .and_then(|x| x.document().ok())
                }),
                None => None,
            };
            let (cmp, before) = match &version_doc {
                Some(b) => (devcompare::compare_with(b, &doc, self.id), Some(b.clone())),
                None if self.version.is_some() => (devcompare::empty(&doc, self.id), None),
                None => (
                    devcompare::compare(&doc, self.id),
                    devcompare::before_doc(&doc, self.id).map(Arc::new),
                ),
            };
            let before =
                before.and_then(|b| Shot::of_changes(&b, self.id, &cmp.changes, Side::Before));
            let after = Shot::of_changes(&doc, self.id, &cmp.changes, Side::After);
            self.cache = Some(Cached {
                doc: doc.clone(),
                version: self.version.clone(),
                version_doc,
                cmp,
                before: before.map(Arc::new),
                after: after.map(Arc::new),
            });
        }
        self.version_name = self
            .version
            .as_ref()
            .and_then(|v| self.versions.iter().find(|(id, ..)| id == v))
            .map(|(_, name, _)| name.clone());
        self.cache.is_some()
    }

    /// The cached comparison, once [`Self::prepare`] has read one.
    fn cached(&self) -> Option<&Cached> {
        self.cache.as_ref()
    }
}

/// One saved version as the picker lists it: (id, name, when).
pub type VersionRow = (String, String, u64);

/// The version the view compares with, after the fallback for a deleted version or a layer that
/// is no longer ready for dev.
fn pick_version(ready: bool, versions: &[VersionRow], current: Option<&str>) -> Option<String> {
    let deleted = current.is_some_and(|v| !versions.iter().any(|(id, ..)| id == v));
    if deleted || (!ready && current.is_none()) {
        if ready {
            None
        } else {
            versions.first().map(|(id, ..)| id.clone())
        }
    } else {
        current.map(str::to_owned)
    }
}

/// What the view shows, built for one version of the document and one "before".
struct Cached {
    doc: Arc<Document>,
    version: Option<String>,
    /// The version's document (read once per version picked).
    version_doc: Option<Arc<Document>>,
    cmp: Comparison,
    before: Option<Arc<Shot>>,
    after: Option<Arc<Shot>>,
}

/// A rectangle in page units: x0, y0, x1, y1.
type PageRect = (f64, f64, f64, f64);

/// A rectangle on screen: x, y, width, height.
type ScreenRect = (f32, f32, f32, f32);

/// One version rendered: its image, the page area it shows and where each listed layer is.
pub struct Shot {
    /// The rendered layer, when the engine could render it.
    image: Option<Arc<gpui::RenderImage>>,
    /// The page area it shows: x0, y0, x1, y1.
    area: PageRect,
    /// The listed layers: their id, the kind of change and their page bounds.
    boxes: Vec<(NodeId, ChangeKind, PageRect)>,
}

/// Which side of the comparison a shot is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Side {
    /// The old version: it outlines what was removed.
    Before,
    /// The new version: it outlines what was added or changed.
    After,
}

impl Shot {
    /// Layer `id` of `doc` rendered, the layers `marks` outlined.
    pub fn new(
        doc: &Document,
        id: NodeId,
        marks: impl Iterator<Item = (NodeId, ChangeKind)>,
    ) -> Option<Self> {
        let area = figcraft_render::export_bounds(doc, id)?;
        let area = (area.x0, area.y0, area.x1, area.y1);
        let image = render_image(doc, id, area);
        let boxes = marks
            .filter_map(|(c, kind)| {
                doc.world_bounds(c)
                    .map(|b| (c, kind, (b.x0, b.y0, b.x1, b.y1)))
            })
            .collect();
        Some(Self { image, area, boxes })
    }

    /// The old version outlines what was removed, the new one what was added or changed.
    fn of_changes(doc: &Document, id: NodeId, changes: &[LayerChange], side: Side) -> Option<Self> {
        Self::new(
            doc,
            id,
            changes
                .iter()
                .filter(|c| c.depth > 0 && shown_on(c.change, side))
                .map(|c| (c.id, c.change)),
        )
    }

    /// Its size in page units.
    pub fn size(&self) -> (f32, f32) {
        (
            (self.area.2 - self.area.0).abs().max(1e-6) as f32,
            (self.area.3 - self.area.1).abs().max(1e-6) as f32,
        )
    }

    /// The rendered image, when the engine could render it.
    pub fn image(&self) -> Option<&Arc<gpui::RenderImage>> {
        self.image.as_ref()
    }

    /// The page area it shows: x0, y0, x1, y1.
    pub fn area(&self) -> (f64, f64, f64, f64) {
        self.area
    }

    /// The listed layers: their id, the kind of change and their page bounds.
    pub fn boxes(&self) -> &[(NodeId, ChangeKind, (f64, f64, f64, f64))] {
        &self.boxes
    }
}

/// Whether a change is outlined on `side`.
fn shown_on(change: ChangeKind, side: Side) -> bool {
    match side {
        Side::Before => change == ChangeKind::Removed,
        Side::After => change != ChangeKind::Removed,
    }
}

/// Render layer `id` of `doc` to a texture, at most [`TEXTURE_SIDE`] pixels on its longer side.
fn render_image(doc: &Document, id: NodeId, area: PageRect) -> Option<Arc<gpui::RenderImage>> {
    let long = (area.2 - area.0).abs().max((area.3 - area.1).abs());
    let scale = if long > 0.0 {
        (f64::from(TEXTURE_SIDE) / long).clamp(0.05, 4.0)
    } else {
        1.0
    };
    let pixmap = figcraft_render::render_node_at(doc, id, scale, figcraft_render::Live::default())?;
    crate::canvas_render::to_render_image(&pixmap)
}

/// Where a version is drawn: its top-left and the screen points per page unit.
#[derive(Clone, Copy)]
struct Place {
    /// Top-left, in the images area's coordinates.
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

    /// The image's rectangle: x, y, width, height.
    fn image(self, shot: &Shot) -> (f32, f32, f32, f32) {
        let size = shot.size();
        (
            self.min.0,
            self.min.1,
            size.0 * self.scale,
            size.1 * self.scale,
        )
    }

    /// Page point → screen, for `shot`.
    fn at(self, shot: &Shot, x: f64, y: f64) -> (f32, f32) {
        (
            self.min.0 + (x - shot.area.0) as f32 * self.scale,
            self.min.1 + (y - shot.area.1) as f32 * self.scale,
        )
    }
}

/// The colour a kind of change is marked with.
pub fn kind_color(k: ChangeKind) -> u32 {
    match k {
        ChangeKind::Added => DEV_ADDED,
        ChangeKind::Removed => DEV_REMOVED,
        ChangeKind::Changed => DEV_CHANGED,
    }
}

/// A change the compare view can ask the host for.
#[derive(Clone, Debug, PartialEq)]
pub enum CompareAction {
    /// Select a layer in the document.
    Select(NodeId),
    /// Back to ready for dev, so the next change compares with how it is now.
    Resolve,
    /// Close the view.
    Close,
}

/// What a surface that hosts the compare view must be able to do.
///
/// The view draws and asks; the host owns the engine and runs the changes. The view never
/// touches the document itself, so the engine's command surface stays the one operation
/// boundary.
pub trait CompareHost: Sized + 'static {
    /// Run a change through the engine.
    fn run_compare_action(&mut self, action: CompareAction, cx: &mut Context<Self>);
}

/// The compare view, as an element.
///
/// `session` is the engine the view reads; `view` is the view's own state, shared with the
/// listeners the element makes. It returns an empty element while there is nothing to compare.
pub fn dev_compare_panel<T: CompareHost>(
    session: &Session,
    view: &Rc<RefCell<CompareView>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut state = view.borrow_mut();
    if !state.prepare(session) {
        return div().into_any_element();
    }
    let mode = state.mode;
    let split = state.split;
    let hovered = state.hovered;
    let version = state.version.clone();
    let versions = state.versions.clone();
    let ready = state.ready;
    let version_name = state.version_name.clone();
    let menu_open = state.menu_open;
    let Some(cache) = state.cached() else {
        return div().into_any_element();
    };
    let t = Theme::new();
    let mut panel = div()
        .id("dev-compare")
        .debug_selector(|| "dev-compare".to_owned())
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .bg(rgb(t.panel))
        .text_color(rgb(t.text));
    panel = panel.child(header("Compare changes", &cache.cmp.name, mode, view, cx));
    let mut body = div()
        .id("dev-compare-body")
        .flex()
        .flex_row()
        .flex_1()
        .min_h_0();
    body = body.child(images_area(
        cache,
        version_name.as_deref(),
        mode,
        split,
        hovered,
        view,
        cx,
    ));
    body = body.child(div().w(px(1.0)).flex_shrink_0().bg(rgb(t.border)));
    body = body.child(change_list(&cache.cmp, hovered, view, cx));
    panel = panel.child(body);
    panel = panel.child(footer(
        &cache.cmp,
        &versions,
        version.as_deref(),
        menu_open,
        view,
        cx,
    ));
    if menu_open {
        panel = panel.child(version_menu(
            &versions,
            version.as_deref(),
            if ready {
                DevStatus::ReadyForDev
            } else {
                DevStatus::None
            },
            view,
            cx,
        ));
    }
    panel.into_any_element()
}

/// The colours the view draws with.
///
/// figcraft reads them from its theme's tokens; Spool's theme has the same roles under its own
/// names, and the dev colours figcraft keeps outside the tokens are [`DEV_CHANGED`] and its
/// success and danger here.
struct Theme {
    panel: u32,
    canvas: u32,
    border: u32,
    text: u32,
    text_secondary: u32,
    text_muted: u32,
    field: u32,
    hover: u32,
    selected: u32,
    accent: u32,
    success: u32,
    danger: u32,
}

impl Theme {
    fn new() -> Self {
        Self {
            panel: theme::tokens_now().panel,
            canvas: theme::tokens_now().canvas,
            border: theme::tokens_now().border,
            text: theme::tokens_now().text,
            text_secondary: theme::tokens_now().text_secondary,
            text_muted: theme::tokens_now().text_tertiary,
            field: theme::tokens_now().field,
            hover: theme::tokens_now().hover,
            selected: theme::tokens_now().selected_row,
            accent: theme::tokens_now().accent,
            success: DEV_ADDED,
            danger: DEV_REMOVED,
        }
    }

    /// The colour a kind of change is marked with.
    fn kind(&self, k: ChangeKind) -> u32 {
        match k {
            ChangeKind::Added => self.success,
            ChangeKind::Removed => self.danger,
            ChangeKind::Changed => DEV_CHANGED,
        }
    }
}

/// The title row: `title` and `name`, the side by side / overlay switch and the close button.
fn header<T: CompareHost>(
    title: &str,
    name: &str,
    mode: Mode,
    view: &Rc<RefCell<CompareView>>,
    cx: &mut Context<T>,
) -> Div {
    let t = Theme::new();
    let mut row = div()
        .h(px(BAR_H))
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .px(px(16.0))
        .gap_2()
        .border_b_1()
        .border_color(rgb(t.border))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.to_owned()),
        )
        .child(
            div()
                .max_w(px(320.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.0))
                .text_color(rgb(t.text_secondary))
                .child(name.to_owned()),
        );
    row = row.child(div().flex_1());
    // Side by side / overlay, as a two-way switch left of the close button.
    for option in [Mode::SideBySide, Mode::Overlay] {
        let on = mode == option;
        let state = Rc::clone(view);
        let label = option.label();
        row = row.child(
            div()
                .id(SharedString::from(format!("compare-mode-{label}")))
                .debug_selector(move || format!("compare-mode-{label}"))
                .h(px(24.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(5.0))
                .text_size(px(11.0))
                .cursor_pointer()
                .when(on, |d| {
                    d.bg(rgb(t.field))
                        .border_1()
                        .border_color(rgb(t.border))
                        .text_color(rgb(t.text))
                })
                .when(!on, |d| {
                    d.text_color(rgb(t.text_secondary))
                        .hover(|style| style.bg(rgb(t.hover)))
                })
                .child(label)
                .on_click(cx.listener(move |_host, _event, _window, cx| {
                    state.borrow_mut().mode = option;
                    cx.notify();
                })),
        );
    }
    row = row.child(
        div()
            .id("compare-close")
            .debug_selector(|| "compare-close".to_owned())
            .size(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .text_size(px(13.0))
            .text_color(rgb(t.text_secondary))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(t.hover)))
            .child("✕")
            .on_click(cx.listener(move |host, _event, _window, cx| {
                host.run_compare_action(CompareAction::Close, cx);
            })),
    );
    row
}

/// The images area: before and after, or a note saying why there is nothing to show.
/// `version_name`: the saved version compared with (`None`: the ready-for-dev snapshot).
fn images_area<T: CompareHost>(
    cache: &Cached,
    version_name: Option<&str>,
    mode: Mode,
    split: f32,
    hovered: Option<NodeId>,
    view: &Rc<RefCell<CompareView>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let t = Theme::new();
    let mut area = div()
        .id("dev-compare-images")
        .debug_selector(|| "dev-compare-images".to_owned())
        .flex_1()
        .min_w_0()
        .h_full()
        .relative()
        .overflow_hidden()
        .bg(rgb(t.canvas));
    let against = version_name.is_some();
    let notice = if !cache.cmp.snapshot {
        Some(if against {
            "This version can't be read."
        } else if cache.cmp.changed {
            "What this changed from isn't known: it changed before FigCraft kept a copy of ready-for-dev frames. Resolve the change (or mark it ready again) to compare from now on."
        } else {
            "Nothing changed since this was marked ready for dev."
        })
    } else if !cache.cmp.changed && against {
        Some("Nothing changed since this version.")
    } else if cache.before.is_some() && cache.after.is_some() {
        None
    } else if against {
        Some("This version doesn't have it: all of it is new.")
    } else {
        None
    };
    if let Some(msg) = notice {
        return area.child(message(&t, msg));
    }
    // The pane geometry, for the slider's pointer: where the image starts and how wide it is.
    let geometry: Rc<Cell<Option<(f32, f32)>>> = Rc::new(Cell::new(None));
    let before = cache.before.clone();
    let after = cache.after.clone();
    let before_label = version_name.unwrap_or("Before").to_owned();
    let after_label = "Now".to_owned();
    let scene = Scene {
        before,
        after,
        before_label,
        after_label,
        mode,
        split,
        hovered,
    };
    let geometry_prepaint = Rc::clone(&geometry);
    let t_prepaint = Theme::new();
    let scene_prepaint = scene.clone();
    area = area.child(
        canvas(
            move |bounds, _window, _cx| {
                let paint = scene_prepaint.paint(bounds, &t_prepaint);
                geometry_prepaint.set(paint.image);
                paint
            },
            move |_bounds, paint, window, app| paint.draw(&t, window, app),
        )
        .absolute()
        .inset_0(),
    );
    if mode == Mode::Overlay {
        let down_state = Rc::clone(view);
        let down_pointer = Rc::clone(&geometry);
        let move_state = Rc::clone(view);
        let move_pointer = Rc::clone(&geometry);
        let up_state = Rc::clone(view);
        area = area.child(
            div()
                .id("compare-split-hit")
                .debug_selector(|| "compare-split-hit".to_owned())
                .absolute()
                .inset_0()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_host, event: &MouseDownEvent, _window, cx| {
                        let Some((x, w)) = down_pointer.get() else {
                            return;
                        };
                        let mut view = down_state.borrow_mut();
                        view.dragging = true;
                        view.split = split_at(x, w, f32::from(event.position.x));
                        drop(view);
                        cx.notify();
                    }),
                )
                .on_mouse_move(
                    cx.listener(move |_host, event: &MouseMoveEvent, _window, cx| {
                        if !move_state.borrow().dragging {
                            return;
                        }
                        let Some((x, w)) = move_pointer.get() else {
                            return;
                        };
                        let mut view = move_state.borrow_mut();
                        view.split = split_at(x, w, f32::from(event.position.x));
                        drop(view);
                        cx.notify();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |_host, _event: &MouseUpEvent, _window, _cx| {
                        up_state.borrow_mut().dragging = false;
                    }),
                ),
        );
    }
    area
}

/// The slider's split from a pointer at `x` over an image starting at `origin` and `width` wide.
fn split_at(origin: f32, width: f32, x: f32) -> f32 {
    ((x - origin) / width.max(1.0)).clamp(0.0, 1.0)
}

/// The two versions to draw: their shots, their labels and how they are laid out.
#[derive(Clone)]
struct Scene {
    before: Option<Arc<Shot>>,
    after: Option<Arc<Shot>>,
    before_label: String,
    after_label: String,
    mode: Mode,
    split: f32,
    hovered: Option<NodeId>,
}

impl Scene {
    /// Compute the geometry of the scene in `bounds`.
    fn paint(&self, bounds: Bounds<Pixels>, t: &Theme) -> ImagesPaint {
        let r = (
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        );
        let mut paint = ImagesPaint {
            area: r,
            canvas: t.canvas,
            panes: Vec::new(),
            labels: Vec::new(),
            missing: Vec::new(),
            slider: None,
            image: None,
        };
        let size = match (&self.before, &self.after) {
            (Some(b), Some(a)) => {
                let (bw, bh) = b.size();
                let (aw, ah) = a.size();
                (bw.max(aw), bh.max(ah))
            }
            (Some(s), None) | (None, Some(s)) => s.size(),
            (None, None) => return paint,
        };
        // Room for the labels above the images.
        let inner = (r.0 + 24.0, r.1 + 20.0, r.2 - 48.0, r.3 - 40.0);
        let label_y = inner.1 + 8.0;
        let area = (inner.0, inner.1 + 22.0, inner.2, inner.3 - 22.0);
        match self.mode {
            Mode::SideBySide => {
                let w = (area.2 - 24.0) / 2.0;
                let left = (area.0, area.1, w, area.3);
                let right = (area.0 + w + 24.0, area.1, w, area.3);
                for (shot, half, label) in [
                    (&self.before, left, &self.before_label),
                    (&self.after, right, &self.after_label),
                ] {
                    let place = Place::fit(half, shot.as_ref().map_or(size, |s| s.size()));
                    paint.labels.push(LabelPaint {
                        text: label.clone(),
                        at: (place.min.0, label_y),
                        right: false,
                    });
                    let img = (
                        place.min.0,
                        place.min.1,
                        size.0 * place.scale,
                        size.1 * place.scale,
                    );
                    match shot {
                        Some(shot) => paint.panes.push(PanePaint {
                            rect: place.image(shot),
                            clip: place.image(shot),
                            shot: Arc::clone(shot),
                            place,
                            hovered: self.hovered,
                        }),
                        None => paint.missing.push(MissingPaint {
                            rect: img,
                            label: label.clone(),
                        }),
                    }
                }
            }
            Mode::Overlay => {
                // One placement for both, from their top-left corners, so layers that stayed
                // put line up.
                let place = Place::fit(area, size);
                let img = (
                    place.min.0,
                    place.min.1,
                    size.0 * place.scale,
                    size.1 * place.scale,
                );
                let split_x = img.0 + img.2 * self.split;
                paint.image = Some((img.0, img.2));
                match &self.after {
                    Some(shot) => paint.panes.push(PanePaint {
                        rect: img,
                        clip: img,
                        shot: Arc::clone(shot),
                        place,
                        hovered: self.hovered,
                    }),
                    None => paint.missing.push(MissingPaint {
                        rect: img,
                        label: self.after_label.clone(),
                    }),
                }
                let clip = (img.0, img.1, (split_x - img.0).clamp(0.0, img.2), img.3);
                match &self.before {
                    Some(shot) => paint.panes.push(PanePaint {
                        rect: img,
                        clip,
                        shot: Arc::clone(shot),
                        place,
                        hovered: self.hovered,
                    }),
                    None => paint.missing.push(MissingPaint {
                        rect: img,
                        label: self.before_label.clone(),
                    }),
                }
                paint.labels.push(LabelPaint {
                    text: self.before_label.clone(),
                    at: (img.0, label_y),
                    right: false,
                });
                paint.labels.push(LabelPaint {
                    text: self.after_label.clone(),
                    at: (img.0 + img.2, label_y),
                    right: true,
                });
                paint.slider = Some(SliderPaint {
                    x: split_x,
                    top: img.1,
                    height: img.3,
                });
            }
        }
        paint
    }
}

/// One version drawn: its image, where it is and what it outlines.
struct PanePaint {
    rect: (f32, f32, f32, f32),
    clip: (f32, f32, f32, f32),
    shot: Arc<Shot>,
    place: Place,
    hovered: Option<NodeId>,
}

/// A label above the images.
struct LabelPaint {
    text: String,
    at: (f32, f32),
    right: bool,
}

/// The stand-in for a side that doesn't have what is compared.
struct MissingPaint {
    rect: (f32, f32, f32, f32),
    label: String,
}

/// The overlay slider.
struct SliderPaint {
    x: f32,
    top: f32,
    height: f32,
}

/// Everything the images canvas draws, computed once in prepaint.
struct ImagesPaint {
    area: (f32, f32, f32, f32),
    canvas: u32,
    panes: Vec<PanePaint>,
    labels: Vec<LabelPaint>,
    missing: Vec<MissingPaint>,
    slider: Option<SliderPaint>,
    /// The image's origin and width, for the slider's pointer.
    image: Option<(f32, f32)>,
}

impl ImagesPaint {
    /// Draw the scene.
    fn draw(&self, t: &Theme, window: &mut Window, app: &mut App) {
        fill_quad(window, self.area, 0.0, Hsla::from(rgb(self.canvas)));
        for missing in &self.missing {
            stroke_quad(window, missing.rect, 1.0, Hsla::from(rgb(t.border)));
            let msg = format!("Not in “{}”", missing.label);
            let lines = wrap(
                window,
                &msg,
                11.0,
                Hsla::from(rgb(t.text_secondary)),
                (missing.rect.2 - 16.0).max(80.0),
            );
            let line_height = 11.0 * 1.3;
            let total = lines.len() as f32 * line_height;
            let mut y = missing.rect.1 + missing.rect.3 / 2.0 - total / 2.0;
            for line in &lines {
                let x = missing.rect.0 + missing.rect.2 / 2.0 - f32::from(line.width()) / 2.0;
                paint_text(window, app, line, (x, y), 11.0);
                y += line_height;
            }
        }
        for pane in &self.panes {
            paint_pane(t, pane, window, app);
        }
        for label in &self.labels {
            let line = shape(
                window,
                &label.text,
                11.0,
                Hsla::from(rgb(t.text_secondary)),
                FontWeight::SEMIBOLD,
            );
            let x = if label.right {
                label.at.0 - f32::from(line.width())
            } else {
                label.at.0
            };
            paint_text(window, app, &line, (x, label.at.1), 11.0);
        }
        if let Some(slider) = &self.slider {
            fill_quad(
                window,
                (slider.x - 1.0, slider.top, 2.0, slider.height),
                0.0,
                Hsla::from(rgb(t.accent)),
            );
            let knob = (
                slider.x - 10.0,
                slider.top + slider.height / 2.0 - 10.0,
                20.0,
                20.0,
            );
            fill_quad(window, knob, 10.0, Hsla::from(rgb(t.accent)));
            let icon = shape(
                window,
                "↔",
                10.0,
                Hsla::from(rgb(0xffffff)),
                FontWeight::NORMAL,
            );
            let x = knob.0 + knob.2 / 2.0 - f32::from(icon.width()) / 2.0;
            let y = knob.1 + knob.3 / 2.0 - 10.0 * 1.3 / 2.0;
            paint_text(window, app, &icon, (x, y), 10.0);
        }
    }
}

/// One version drawn: its image, its border and its outlined layers (the hovered one filled).
fn paint_pane(t: &Theme, pane: &PanePaint, window: &mut Window, app: &mut App) {
    let _ = app;
    fill_quad(window, pane.rect, 0.0, Hsla::from(rgb(t.canvas)));
    if let Some(image) = &pane.shot.image {
        let _ = window.paint_image(
            bounds_of(pane.clip),
            bounds_of(pane.rect),
            Corners::all(px(0.0)),
            Arc::clone(image),
            0,
            false,
        );
    }
    stroke_quad(window, pane.rect, 1.0, Hsla::from(rgb(t.border)));
    for (id, kind, b) in &pane.shot.boxes {
        let a = pane.place.at(&pane.shot, b.0, b.1);
        let z = pane.place.at(&pane.shot, b.2, b.3);
        let rect = (
            a.0.min(z.0) - 1.0,
            a.1.min(z.1) - 1.0,
            (a.0 - z.0).abs() + 2.0,
            (a.1 - z.1).abs() + 2.0,
        );
        let visible = (
            rect.0.max(pane.clip.0),
            rect.1.max(pane.clip.1),
            (rect.0 + rect.2).min(pane.clip.0 + pane.clip.2) - rect.0.max(pane.clip.0),
            (rect.1 + rect.3).min(pane.clip.1 + pane.clip.3) - rect.1.max(pane.clip.1),
        );
        if visible.2 <= 0.0 || visible.3 <= 0.0 {
            continue;
        }
        let col = t.kind(*kind);
        let hot = pane.hovered == Some(*id);
        if hot {
            fill_quad(window, rect, 0.0, Hsla::from(rgba((col << 8) | 0x2e)));
        }
        stroke_quad(
            window,
            rect,
            if hot { 2.0 } else { 1.0 },
            Hsla::from(rgb(col)),
        );
    }
}

/// `msg` in the middle of the images' area.
fn message(t: &Theme, msg: &str) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .px(px(60.0))
        .bg(rgb(t.canvas))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(t.text_secondary))
                .child(msg.to_owned()),
        )
}

/// The changed layers with their property changes; a click on a layer selects it.
fn change_list<T: CompareHost>(
    cmp: &Comparison,
    hovered: Option<NodeId>,
    view: &Rc<RefCell<CompareView>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let t = Theme::new();
    let mut list = div()
        .id("dev-compare-list")
        .debug_selector(|| "dev-compare-list".to_owned())
        .w(px(LIST_W))
        .flex_shrink_0()
        .h_full()
        .flex()
        .flex_col();
    list = list.child(
        div()
            .h(px(36.0))
            .flex_shrink_0()
            .flex()
            .items_center()
            .px(px(16.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .child(summary(cmp)),
    );
    let mut rows = div()
        .id("dev-compare-rows")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll();
    for c in &cmp.changes {
        rows = rows.child(change_row(&t, c, hovered, view, cx));
        rows = rows.child(property_lines(
            &t,
            c.depth,
            c.properties.iter().map(|p| p.text.as_str()),
        ));
    }
    if cmp.truncated {
        rows = rows.child(
            div()
                .px(px(16.0))
                .py(px(6.0))
                .text_size(px(11.0))
                .text_color(rgb(t.text_secondary))
                .child(format!(
                    "Only the first {} changed layers are listed.",
                    devcompare::MAX_CHANGES
                )),
        );
    }
    list = list.child(rows);
    list
}

/// The list's summary line: how many layers, and what changed in them.
fn summary(cmp: &Comparison) -> String {
    if !cmp.snapshot {
        return "Changes unknown".to_owned();
    }
    if cmp.changes.is_empty() {
        return "No changes".to_owned();
    }
    let mut parts: Vec<String> = Vec::new();
    if cmp.modified > 0 {
        parts.push(format!("{} changed", cmp.modified));
    }
    if cmp.added > 0 {
        parts.push(format!("{} added", cmp.added));
    }
    if cmp.removed > 0 {
        parts.push(format!("{} removed", cmp.removed));
    }
    format!("{} layers · {}", cmp.changes.len(), parts.join(", "))
}

/// One changed layer in the list of changes.
fn change_row<T: CompareHost>(
    t: &Theme,
    c: &LayerChange,
    hovered: Option<NodeId>,
    view: &Rc<RefCell<CompareView>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let indent = 16.0 + (c.depth.min(6) as f32) * 10.0;
    let col = t.kind(c.change);
    let id = c.id;
    let selected = hovered == Some(id);
    let removed = c.change == ChangeKind::Removed;
    let name = if c.layers > 1 {
        format!("{} ({} layers)", c.name, c.layers)
    } else {
        c.name.clone()
    };
    let mut row = div()
        .id(SharedString::from(format!("dev-compare-change-{id}")))
        .debug_selector(move || format!("dev-compare-change-{id}"))
        .h(px(28.0))
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .pl(px(indent + 3.0))
        .pr(px(16.0))
        .rounded(px(5.0))
        .when(selected, |d| d.bg(rgb(t.selected)))
        .when(!selected, |d| d.hover(|style| style.bg(rgb(t.hover))))
        .when(!removed, |d| d.cursor_pointer())
        .child(div().size(px(6.0)).rounded_full().bg(rgb(col)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(11.0))
                .text_color(rgb(if removed { t.text_secondary } else { t.text }))
                .when(removed, |d| d.line_through())
                .child(name),
        )
        .child(
            div()
                .h(px(16.0))
                .px(px(5.0))
                .flex()
                .items_center()
                .rounded(px(4.0))
                .text_size(px(9.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(col))
                .bg(rgba((col << 8) | 0x26))
                .child(c.change.label().to_owned()),
        );
    let over = Rc::clone(view);
    row = row.on_hover(cx.listener(move |_host, on: &bool, _window, cx| {
        let mut state = over.borrow_mut();
        if *on {
            state.hovered = Some(id);
        } else if state.hovered == Some(id) {
            state.hovered = None;
        }
        drop(state);
        cx.notify();
    }));
    if !removed {
        row = row.on_click(cx.listener(move |host, _event, _window, cx| {
            host.run_compare_action(CompareAction::Select(id), cx);
        }));
    }
    row
}

/// The property changes under a [`change_row`] (`width 120 → 136`).
fn property_lines<'a>(t: &Theme, depth: usize, lines: impl Iterator<Item = &'a str>) -> Div {
    let indent = 16.0 + (depth.min(6) as f32) * 10.0;
    let mut block = div().flex().flex_col();
    let mut any = false;
    for text in lines {
        any = true;
        block = block.child(
            div()
                .pl(px(indent + 12.0))
                .pr(px(16.0))
                .py(px(2.0))
                .text_size(px(10.0))
                .text_color(rgb(t.text_secondary))
                .child(text.to_owned()),
        );
    }
    if any {
        block = block.pb(px(4.0));
    }
    block
}

/// Resolve and Close, and left of them what it compares with: the snapshot from when it was
/// marked ready for dev or one of the saved versions.
fn footer<T: CompareHost>(
    cmp: &Comparison,
    versions: &[VersionRow],
    version: Option<&str>,
    menu_open: bool,
    view: &Rc<RefCell<CompareView>>,
    cx: &mut Context<T>,
) -> Div {
    let t = Theme::new();
    let mut column = div().flex_shrink_0().flex().flex_col();
    column = column.child(div().h(px(1.0)).bg(rgb(t.border)));
    let mut row = div()
        .h(px(BAR_H))
        .flex()
        .items_center()
        .justify_between()
        .px(px(16.0));
    let mut left = div().flex().items_center().gap_2();
    if !versions.is_empty() {
        left = left.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(t.text_secondary))
                .child("Compare with"),
        );
        let picked = version.and_then(|v| versions.iter().find(|(id, ..)| id == v));
        let label = picked.map_or_else(
            || "When marked ready".to_owned(),
            |(_, name, _)| name.clone(),
        );
        let state = Rc::clone(view);
        left = left.child(
            div()
                .id("compare-version")
                .debug_selector(|| "compare-version".to_owned())
                .w(px(220.0))
                .h(px(26.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .rounded(px(5.0))
                .border_1()
                .border_color(rgb(if menu_open { t.accent } else { t.border }))
                .text_size(px(11.0))
                .cursor_pointer()
                .child(
                    div()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label),
                )
                .child("▾")
                .on_click(cx.listener(move |_host, _event, _window, cx| {
                    let mut state = state.borrow_mut();
                    state.menu_open = !state.menu_open;
                    drop(state);
                    cx.notify();
                })),
        );
    }
    row = row.child(left);
    let mut right = div().flex().items_center().gap_2();
    if version.is_none() {
        let enabled = cmp.changed;
        right = right.child(
            div()
                .id("compare-resolve")
                .debug_selector(|| "compare-resolve".to_owned())
                .h(px(26.0))
                .px(px(10.0))
                .flex()
                .items_center()
                .rounded(px(5.0))
                .border_1()
                .border_color(rgb(t.border))
                .text_size(px(11.0))
                .when(enabled, |d| {
                    d.text_color(rgb(t.text))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(t.hover)))
                })
                .when(!enabled, |d| d.text_color(rgb(t.text_muted)))
                .child("Resolve change")
                .when(enabled, |d| {
                    d.on_click(cx.listener(move |host, _event, _window, cx| {
                        host.run_compare_action(CompareAction::Resolve, cx);
                    }))
                }),
        );
    }
    right = right.child(
        div()
            .id("compare-close-footer")
            .debug_selector(|| "compare-close-footer".to_owned())
            .h(px(26.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .rounded(px(5.0))
            .border_1()
            .border_color(rgb(t.border))
            .text_size(px(11.0))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(t.hover)))
            .child("Close")
            .on_click(cx.listener(move |host, _event, _window, cx| {
                host.run_compare_action(CompareAction::Close, cx);
            })),
    );
    row = row.child(right);
    column.child(row)
}

/// The version picker, above the footer while it is open.
fn version_menu<T: CompareHost>(
    versions: &[VersionRow],
    version: Option<&str>,
    status: DevStatus,
    view: &Rc<RefCell<CompareView>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let t = Theme::new();
    let mut menu = div()
        .id("compare-version-menu")
        .debug_selector(|| "compare-version-menu".to_owned())
        .absolute()
        .bottom(px(BAR_H + 1.0))
        .left(px(16.0))
        .w(px(260.0))
        .flex()
        .flex_col()
        .gap_1()
        .rounded_sm()
        .border_1()
        .border_color(rgb(t.border))
        .bg(rgb(theme::tokens_now().field))
        .px(px(6.0))
        .py(px(4.0));
    if status == DevStatus::ReadyForDev {
        menu = menu.child(version_option(
            &t,
            "When marked ready",
            "",
            version.is_none(),
            None,
            view,
            cx,
        ));
    }
    let now = figcraft_engine::cmd::comment::now_secs();
    for (id, name, time) in versions {
        menu = menu.child(version_option(
            &t,
            name,
            &ago_long(now, *time),
            version == Some(id.as_str()),
            Some(id.clone()),
            view,
            cx,
        ));
    }
    menu
}

/// One row of the version picker.
fn version_option<T: CompareHost>(
    t: &Theme,
    label: &str,
    detail: &str,
    picked: bool,
    version: Option<String>,
    view: &Rc<RefCell<CompareView>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let state = Rc::clone(view);
    let id = format!("compare-version-option-{label}");
    div()
        .id(SharedString::from(id.clone()))
        .debug_selector(move || id.clone())
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px(px(6.0))
        .py(px(4.0))
        .rounded_sm()
        .text_size(px(11.0))
        .cursor_pointer()
        .when(picked, |d| d.bg(rgb(t.selected)))
        .when(!picked, |d| d.hover(|style| style.bg(rgb(t.hover))))
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.to_owned()),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(t.text_muted))
                .child(detail.to_owned()),
        )
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            let mut state = state.borrow_mut();
            state.version = version.clone();
            state.menu_open = false;
            drop(state);
            cx.notify();
        }))
}

// ═══════════════════════════════════════════════════════════════════════════
// Painting
// ═══════════════════════════════════════════════════════════════════════════

/// A transparent colour.
fn transparent() -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.0,
    }
}

/// A rectangle as window bounds.
fn bounds_of(r: (f32, f32, f32, f32)) -> Bounds<Pixels> {
    Bounds::new(point(px(r.0), px(r.1)), size(px(r.2), px(r.3)))
}

/// Fill a rectangle with rounded corners.
fn fill_quad(window: &mut Window, r: (f32, f32, f32, f32), radius: f32, color: Hsla) {
    window.paint_quad(PaintQuad {
        bounds: bounds_of(r),
        corner_radii: Corners::all(px(radius)),
        background: color.into(),
        border_widths: Edges::default(),
        border_color: transparent(),
        border_style: BorderStyle::default(),
    });
}

/// Stroke a rectangle.
fn stroke_quad(window: &mut Window, r: (f32, f32, f32, f32), width: f32, color: Hsla) {
    let w = px(width);
    window.paint_quad(PaintQuad {
        bounds: bounds_of(r),
        corner_radii: Corners::all(px(0.0)),
        background: transparent().into(),
        border_widths: Edges {
            top: w,
            bottom: w,
            left: w,
            right: w,
        },
        border_color: color,
        border_style: BorderStyle::default(),
    });
}

/// A line of text, shaped so it can be measured and painted.
fn shape(
    window: &mut Window,
    text: &str,
    size: f32,
    color: Hsla,
    weight: FontWeight,
) -> ShapedLine {
    let mut font = window.text_style().font();
    font.weight = weight;
    let run = TextRun {
        len: text.len(),
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(SharedString::from(text.to_owned()), px(size), &[run], None)
}

/// Paint a shaped line at `at`.
fn paint_text(window: &mut Window, app: &mut App, line: &ShapedLine, at: (f32, f32), size: f32) {
    let _ = line.paint(
        point(px(at.0), px(at.1)),
        px(size * 1.3),
        TextAlign::Left,
        None,
        window,
        app,
    );
}

/// `text` wrapped to `max_w`, as lines that can be measured and painted.
fn wrap(window: &mut Window, text: &str, size: f32, color: Hsla, max_w: f32) -> Vec<ShapedLine> {
    let mut lines = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_owned()
        } else {
            format!("{current} {word}")
        };
        let width = f32::from(shape(window, &candidate, size, color, FontWeight::NORMAL).width());
        if width > max_w && !current.is_empty() {
            lines.push(shape(window, &current, size, color, FontWeight::NORMAL));
            current = word.to_owned();
        } else {
            current = candidate;
        }
    }
    if !current.is_empty() {
        lines.push(shape(window, &current, size, color, FontWeight::NORMAL));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::NodeKind;
    use serde_json::json;

    #[test]
    fn the_view_asks_for_the_layer_and_the_version() {
        let view = CompareView::requested(&json!({ "id": 7, "version": "v1" })).expect("a view");
        assert_eq!(view.id, NodeId(7));
        assert_eq!(view.version.as_deref(), Some("v1"));
        assert_eq!(view.mode, Mode::SideBySide);
        assert!((view.split - 0.5).abs() < f32::EPSILON);

        let view = CompareView::requested(&json!({ "id": 7 })).expect("a view");
        assert_eq!(view.version, None);
        assert_eq!(CompareView::requested(&json!({})).map(|v| v.id), None);
    }

    #[test]
    fn a_deleted_version_falls_back_to_the_ready_snapshot() {
        let versions = vec![
            ("v2".to_owned(), "Second".to_owned(), 2),
            ("v1".to_owned(), "First".to_owned(), 1),
        ];
        assert_eq!(
            pick_version(true, &versions, Some("gone")),
            None,
            "a deleted version on a ready layer falls back to the snapshot"
        );
        assert_eq!(
            pick_version(false, &versions, Some("gone")),
            Some("v2".to_owned()),
            "and on a layer that is not ready, to the newest version"
        );
        assert_eq!(
            pick_version(false, &versions, None),
            Some("v2".to_owned()),
            "a layer that is not ready always compares with a version"
        );
        assert_eq!(
            pick_version(true, &versions, Some("v1")),
            Some("v1".to_owned()),
            "a version that still exists stays picked"
        );
        assert_eq!(
            pick_version(false, &[], None),
            None,
            "and with no versions at all there is nothing to compare"
        );
    }

    #[test]
    fn the_old_side_outlines_removals_and_the_new_side_the_rest() {
        assert!(shown_on(ChangeKind::Removed, Side::Before));
        assert!(!shown_on(ChangeKind::Removed, Side::After));
        assert!(shown_on(ChangeKind::Added, Side::After));
        assert!(!shown_on(ChangeKind::Added, Side::Before));
        assert!(shown_on(ChangeKind::Changed, Side::After));
        assert!(!shown_on(ChangeKind::Changed, Side::Before));
    }

    #[test]
    fn a_shot_outlines_the_changed_layers_of_its_side() {
        let mut before = Document::new("Project");
        let page = before.pages[0];
        let frame = before
            .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 200.0, 100.0)
            .expect("a frame");
        let kept = before
            .create(frame, NodeKind::Rectangle, "Kept", 10.0, 10.0, 40.0, 20.0)
            .expect("a rectangle");
        let gone = before
            .create(frame, NodeKind::Rectangle, "Gone", 60.0, 10.0, 40.0, 20.0)
            .expect("a rectangle");
        let mut now = before.clone();
        now.remove(gone).expect("the removed layer");
        now.node_mut(kept).expect("the kept layer").width = 50.0;
        now.create(frame, NodeKind::Rectangle, "New", 110.0, 10.0, 40.0, 20.0)
            .expect("a rectangle");
        let cmp = devcompare::compare_with(&before, &now, frame);
        let old = Shot::of_changes(&before, frame, &cmp.changes, Side::Before).expect("a shot");
        let new = Shot::of_changes(&now, frame, &cmp.changes, Side::After).expect("a shot");
        assert!(
            old.boxes
                .iter()
                .any(|(id, kind, _)| *id == gone && *kind == ChangeKind::Removed),
            "the old side outlines what was removed"
        );
        assert!(
            !old.boxes.iter().any(|(id, ..)| *id == kept),
            "the old side leaves unchanged layers alone"
        );
        assert!(
            new.boxes
                .iter()
                .any(|(id, kind, _)| *id == kept && *kind == ChangeKind::Changed),
            "the new side outlines what changed"
        );
        assert!(
            new.boxes
                .iter()
                .any(|(_, kind, _)| *kind == ChangeKind::Added),
            "and what was added"
        );
        assert!(
            !new.boxes.iter().any(|(id, ..)| *id == gone),
            "the new side does not outline what was removed"
        );
    }

    #[test]
    fn the_summary_counts_each_kind() {
        let mut before = Document::new("Project");
        let page = before.pages[0];
        let frame = before
            .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 200.0, 100.0)
            .expect("a frame");
        let kept = before
            .create(frame, NodeKind::Rectangle, "Kept", 10.0, 10.0, 40.0, 20.0)
            .expect("a rectangle");
        let gone = before
            .create(frame, NodeKind::Rectangle, "Gone", 60.0, 10.0, 40.0, 20.0)
            .expect("a rectangle");
        let mut now = before.clone();
        now.remove(gone).expect("the removed layer");
        now.node_mut(kept).expect("the kept layer").width = 50.0;
        now.create(frame, NodeKind::Rectangle, "New", 110.0, 10.0, 40.0, 20.0)
            .expect("a rectangle");
        let cmp = devcompare::compare_with(&before, &now, frame);
        let line = summary(&cmp);
        assert!(line.contains("1 changed"), "the changed layer: {line}");
        assert!(line.contains("1 added"), "the added layer: {line}");
        assert!(line.contains("1 removed"), "the removed layer: {line}");
        assert!(line.starts_with(&format!("{} layers", cmp.changes.len())));
    }

    #[test]
    fn a_version_is_fitted_and_centred_at_most_double() {
        let place = Place::fit((0.0, 0.0, 200.0, 200.0), (100.0, 50.0));
        assert!((place.scale - 2.0).abs() < f32::EPSILON, "capped at 200%");
        assert!((place.min.0 - 0.0).abs() < f32::EPSILON);
        assert!((place.min.1 - 50.0).abs() < f32::EPSILON, "centred");

        let place = Place::fit((10.0, 20.0, 100.0, 100.0), (100.0, 100.0));
        assert!((place.scale - 1.0).abs() < f32::EPSILON);
        assert!((place.min.0 - 10.0).abs() < f32::EPSILON);
        assert!((place.min.1 - 20.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_slider_pointer_clamps_to_the_image() {
        assert!((split_at(100.0, 200.0, 200.0) - 0.5).abs() < f32::EPSILON);
        assert!((split_at(100.0, 200.0, 50.0) - 0.0).abs() < f32::EPSILON);
        assert!((split_at(100.0, 200.0, 500.0) - 1.0).abs() < f32::EPSILON);
        assert!((split_at(100.0, 0.0, 100.0) - 0.0).abs() < f32::EPSILON);
    }

    #[test]
    fn the_three_kinds_of_change_have_three_colours() {
        let t = Theme::new();
        assert_eq!(t.kind(ChangeKind::Added), DEV_ADDED);
        assert_eq!(t.kind(ChangeKind::Removed), DEV_REMOVED);
        assert_eq!(t.kind(ChangeKind::Changed), DEV_CHANGED);
        assert_eq!(kind_color(ChangeKind::Added), DEV_ADDED);
    }

    #[test]
    fn a_layer_that_is_not_ready_and_has_no_versions_shows_nothing() {
        let mut doc = Document::new("Project");
        let page = doc.pages[0];
        let frame = doc
            .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        let session = Session::with_document(doc);
        let mut view = CompareView::new(frame, None);
        assert!(
            !view.prepare(&session),
            "nothing to compare with: not ready, no versions"
        );
        assert_eq!(view.version, None);
    }
}
