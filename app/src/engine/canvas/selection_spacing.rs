//! Selection spacing: the distances between selected layers, drawn on the canvas.
//!
//! Ported from figcraft's `ui-egui/src/canvas/selection_spacing.rs`, which is
//! the specification. The geometry is the engine's: `selection_spacing` groups
//! the selection into tracks (columns for horizontal spacing, rows for
//! vertical) and publishes each axis's tracks and their uniform gap. This
//! layer turns that into screen-space handles, and draws them.
//!
//! # What is measured
//!
//! A handle sits in the gap between two neighbouring tracks, at the middle of
//! the gap along the axis and at the middle of the cross-axis overlap of the
//! layers on either side. Its value is the gap between the tracks' bounds, in
//! page units: the distance a drag would set.
//!
//! A handle is left out where the cross-axis overlap is too short on screen
//! (zoomed out, or small layers): it would cover the layers and take presses
//! meant for them. The grip shrinks with that overlap ([`grip_scale`]): full
//! size from 48 screen pixels, down to half size, hidden below 24.
//!
//! # When it shows
//!
//! [`available`] is figcraft's `available`: the Design tab is open with no
//! picker over the canvas, the Move tool is active and not busy, and no text
//! or vector is being edited. The layer is told the Design-tab part by the
//! canvas (`active` on the layer).
//!
//! # What is not here
//!
//! The reference file also draws the smart selection's reorder rings and runs
//! the reorder drag. That is a separate slice (`selection_reorder`), not
//! spacing, and is not ported here.
//!
//! Nor is the gap drag: this layer draws each grip and takes the press that
//! would start one, but it writes nothing. The reference turns the press into
//! an `arrange.spacing` command on every move (quantised by the modifiers,
//! divided by the zoom) and commits the interaction on the release. That
//! needs a gesture in the state ([`SpacingState::grab`] is its first half),
//! the engine's command with `fromGesture`, and the canvas's pointer capture
//! to keep the moves coming.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::Document;
use figcraft_engine::selection_spacing::Axis;
use figcraft_engine::{Session, ToolId, ViewState};
use figcraft_geom::Rect;
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, CursorStyle, Hitbox, HitboxBehavior,
    Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, PaintQuad,
    ParentElement, Pixels, Point as GPoint, ShapedLine, SharedString, Styled, TextAlign, TextRun,
    Window,
};

use super::{page_to_screen, Viewport};
use crate::theme;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The cross-axis extent, in screen pixels, below which a grip is hidden.
const GRIP_HIDE_BELOW: f32 = 24.0;

/// The cross-axis extent, in screen pixels, from which a grip is full size.
const GRIP_FULL_FROM: f32 = 48.0;

/// The hit size of a handle across its axis, at full size: figcraft's
/// `vec2(24.0, 10.0)` turned with the axis.
const HIT_LONG: f32 = 24.0;
const HIT_SHORT: f32 = 10.0;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// The size of a spacing grip (1 = full) beside layers `extent` screen pixels
/// across, or `None` where that is too small to show one: full size from
/// [`GRIP_FULL_FROM`], down to half size, hidden below [`GRIP_HIDE_BELOW`].
///
/// figcraft's `handles::grip_scale`, shared there with the auto-layout padding
/// grips; Spool's handles layer has no grip of its own yet, so the rule lives
/// here until a second caller needs it.
pub fn grip_scale(extent: f32) -> Option<f32> {
    (extent >= GRIP_HIDE_BELOW).then(|| (extent / GRIP_FULL_FROM).clamp(0.5, 1.0))
}

/// One spacing handle, in screen space.
#[derive(Clone, Debug, PartialEq)]
pub struct SpacingHandle {
    /// The gap the handle sits in, in page units: the value a drag sets.
    pub value: f64,
    /// Where the handle is drawn, in window pixels.
    pub center: GPoint<f32>,
    /// What a press must land in to grab it, in window pixels.
    pub hit: Bounds<Pixels>,
    /// The grip's size (1 = full), from the cross-axis extent on screen.
    pub scale: f32,
    /// Whether the axis is vertical (a column gap) rather than horizontal.
    pub vertical: bool,
}

/// The union of the world bounds of `ids`, or `None` when none has any.
fn bounds(doc: &Document, ids: &[figcraft_doc::NodeId]) -> Option<Rect> {
    ids.iter()
        .filter_map(|id| doc.world_bounds(*id))
        .reduce(|a, b| a.union(b))
}

/// The spacing handles of one axis, in screen space.
///
/// One handle per pair of neighbouring tracks, and per cross-axis overlap of
/// their layers: the same sweep as the reference, so a large column beside a
/// small one gets one handle per row rather than one per object pair. Empty
/// when the zoom is not a positive finite number (no screen geometry).
pub fn handles(
    doc: &Document,
    axis: &Axis,
    view: &ViewState,
    viewport: Viewport,
) -> Vec<SpacingHandle> {
    if !(view.zoom.is_finite() && view.zoom > 0.0) {
        return Vec::new();
    }
    let zoom = view.zoom;
    let cross = |b: Rect| {
        if axis.vertical {
            (b.x0, b.x1)
        } else {
            (b.y0, b.y1)
        }
    };
    let mut out = Vec::new();
    for pair in axis.tracks.windows(2) {
        let [a, b] = pair else { continue };
        let (Some(ab), Some(bb)) = (bounds(doc, &a.ids), bounds(doc, &b.ids)) else {
            continue;
        };
        let gap = axis.start(bb) - axis.end(ab);
        let middle = (axis.start(bb) + axis.end(ab)) * 0.5;
        // Intersect neighbouring tracks' cross-axis spans in a sweep: one
        // handle per row/cell, without comparing every object in a large
        // column to every object in the next one.
        let mut aa: Vec<_> = a
            .ids
            .iter()
            .filter_map(|id| doc.world_bounds(*id))
            .map(cross)
            .collect();
        let mut bs: Vec<_> = b
            .ids
            .iter()
            .filter_map(|id| doc.world_bounds(*id))
            .map(cross)
            .collect();
        aa.sort_by(|a, b| a.0.total_cmp(&b.0));
        bs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut i, mut j) = (0, 0);
        while let (Some(a), Some(b)) = (aa.get(i), bs.get(j)) {
            let (lo, hi) = (a.0.max(b.0), a.1.min(b.1));
            if hi > lo {
                if let Some(scale) = grip_scale(((hi - lo) * zoom) as f32) {
                    let c = (lo + hi) * 0.5;
                    let center = if axis.vertical {
                        page_to_screen(view, viewport, c, middle)
                    } else {
                        page_to_screen(view, viewport, middle, c)
                    };
                    let (w, h) = if axis.vertical {
                        (HIT_LONG, HIT_SHORT)
                    } else {
                        (HIT_SHORT, HIT_LONG)
                    };
                    out.push(SpacingHandle {
                        value: gap,
                        center,
                        hit: Bounds::centered_at(
                            point(px(center.x), px(center.y)),
                            size(px(w * scale), px(h * scale)),
                        ),
                        scale,
                        vertical: axis.vertical,
                    });
                }
            }
            if a.1 <= b.1 {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out
}

/// Whether the spacing handles may show or take a press.
///
/// `design` is the caller's answer for figcraft's `right_tab == Design &&
/// picker.is_none()`: the canvas does not know the Inspector's tab or the
/// colour picker, so it is passed in ([`SelectionSpacingLayer::active`]).
/// The rest is read here: the Move tool, no gesture under way, and no text or
/// vector being edited.
pub fn available(session: &Session, design: bool) -> bool {
    design
        && session.tool.tool == ToolId::Move
        && !session.tool.busy()
        && session
            .ds()
            .is_ok_and(|d| d.text_edit.is_none() && d.vector_edit.is_none())
}

/// A number as the canvas labels it: figcraft's `widgets::fmt_num`, word for
/// word. Rounded to two decimals, an integer without a decimal point, and a
/// value that is not finite as no text at all.
pub fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let r = (v * 100.0).round() / 100.0;
    if (r - r.round()).abs() < 1e-9 {
        format!("{}", r.round() as i64)
    } else {
        format!("{r}")
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// figcraft's `handles::PINK`: the grip's colour.
const GRIP_HEX: u32 = 0xf2488c;

/// The grip's long side, across the gap, in logical pixels at full size: the
/// press target is 24 across, so the pill stays inside it.
const GRIP_LONG: f32 = 20.0;

/// The grip's thickness, along the gap, in logical pixels at full size: the
/// press target is 10 along, so the pill stays inside it.
const GRIP_SHORT: f32 = 8.0;

/// The corner radius of a grip's pill, at full size.
const GRIP_RADIUS: f32 = 4.0;

/// The space between a grip and its value, in logical pixels at full size.
const LABEL_GAP: f32 = 4.0;

/// The size of a grip's value, in points at full size.
const LABEL_PT: f32 = 10.0;

/// A value's line box, as a multiple of the point size.
const LABEL_LINE: f32 = 1.2;

/// The pill drawn for `h`: centred on its handle, its long side across the
/// gap (the way the press target lies) and its size from the handle's scale.
///
/// A row gap's pill lies wide in the band between the rows; a column gap's
/// stands tall between the columns, where a wide one would cover them.
pub fn grip(h: &SpacingHandle) -> Bounds<Pixels> {
    let (w, ht) = if h.vertical {
        (GRIP_LONG, GRIP_SHORT)
    } else {
        (GRIP_SHORT, GRIP_LONG)
    };
    Bounds::centered_at(
        point(px(h.center.x), px(h.center.y)),
        size(px(w * h.scale), px(ht * h.scale)),
    )
}

/// Where `h`'s value leaves its pill: the middle of the pill's right edge for
/// a row gap, of its top edge for a column gap, so the value reads out of the
/// gap rather than over the layers beside it. Scaled with the grip.
pub fn label(h: &SpacingHandle) -> GPoint<f32> {
    if h.vertical {
        point(h.center.x + GRIP_LONG / 2.0 * h.scale, h.center.y)
    } else {
        point(h.center.x, h.center.y - GRIP_LONG / 2.0 * h.scale)
    }
}

/// The cursor a grip asks for: up and down across a row gap, left and right
/// across a column gap.
fn cursor(h: &SpacingHandle) -> CursorStyle {
    if h.vertical {
        CursorStyle::ResizeUpDown
    } else {
        CursorStyle::ResizeLeftRight
    }
}

/// Every grip to draw this frame: both axes' handles when spacing is
/// available, and none when it is not.
pub fn on_screen(session: &Session, design: bool, viewport: Viewport) -> Vec<SpacingHandle> {
    if !available(session, design) {
        return Vec::new();
    }
    let Ok(ds) = session.ds() else {
        return Vec::new();
    };
    let layout = figcraft_engine::selection_spacing::selection_spacing(&ds.doc, &ds.selection);
    [layout.horizontal.as_ref(), layout.vertical.as_ref()]
        .into_iter()
        .flatten()
        .flat_map(|axis| handles(&ds.doc, axis, &ds.view, viewport))
        .collect()
}

/// The grip under `at`, if any: the first whose press target contains it.
pub fn hit(handles: &[SpacingHandle], at: GPoint<f32>) -> Option<&SpacingHandle> {
    handles
        .iter()
        .find(|h| h.hit.contains(&point(px(at.x), px(at.y))))
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What the spacing layer remembers between frames.
#[derive(Clone, Debug)]
pub struct SpacingState {
    /// Where the canvas is: the layer's own bounds.
    pub viewport: Viewport,
    /// The layer's hitbox: the cursor is set on it and a press captures it.
    pub hitbox: Option<Hitbox>,
    /// The grip a press grabbed, until the release. A drag would drive the gap
    /// from here; this layer only holds the press.
    pub grab: Option<SpacingHandle>,
}

impl Default for SpacingState {
    fn default() -> Self {
        Self {
            viewport: Viewport::empty(),
            hitbox: None,
            grab: None,
        }
    }
}

/// The selection-spacing layer: the gap grips over the canvas, and the press
/// that grabs one.
///
/// A plain element rather than an entity, for the same reason as the measure
/// layer: it is mounted over the canvas and must be drawn again whenever the
/// canvas is (a pan moves every grip), so it must not be cached the way an
/// entity's element is. What it remembers between frames lives in a cell the
/// canvas owns ([`SpacingState`]).
///
/// It writes nothing: the grips are read from the selection, and a press only
/// grabs. The gap drag the reference runs is not here (see the module docs).
pub struct SelectionSpacingLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// Where the canvas is, and the grip a press grabbed.
    state: Rc<RefCell<SpacingState>>,
    /// Whether the Design tab is open with no picker over the canvas.
    design: bool,
}

impl SelectionSpacingLayer {
    /// A layer over the canvas with a state of its own.
    pub fn new(session: Rc<RefCell<Session>>) -> Self {
        Self::with_state(session, Rc::new(RefCell::new(SpacingState::default())))
    }

    /// A layer over the canvas with a state the canvas already owns.
    pub fn with_state(session: Rc<RefCell<Session>>, state: Rc<RefCell<SpacingState>>) -> Self {
        Self {
            session,
            state,
            design: false,
        }
    }

    /// Whether the Design tab is open with no picker over the canvas: the
    /// half of [`available`] the canvas knows.
    pub fn active(mut self, active: bool) -> Self {
        self.design = active;
        self
    }

    /// The layer's state, for a canvas that owns it.
    pub fn state(&self) -> Rc<RefCell<SpacingState>> {
        Rc::clone(&self.state)
    }

    /// The layer's element: the grips, their cursor, and the press that grabs
    /// one.
    pub fn element(self) -> impl IntoElement {
        let design = self.design;
        let down_session = Rc::clone(&self.session);
        let down_state = Rc::clone(&self.state);
        let move_session = Rc::clone(&self.session);
        let move_state = Rc::clone(&self.state);
        let up_state = Rc::clone(&self.state);
        let prepaint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        let paint_state = Rc::clone(&self.state);
        div()
            .id("selection-spacing-layer")
            .debug_selector(|| "selection-spacing-layer".to_string())
            .absolute()
            .size_full()
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                on_mouse_down(&down_session, design, &down_state, event, window, cx);
            })
            .on_mouse_move(move |event, window, _cx| {
                on_mouse_move(&move_session, design, &move_state, event, window);
            })
            .on_mouse_up(MouseButton::Left, move |_event, window, cx| {
                on_mouse_up(&up_state, window, cx);
            })
            .child(
                canvas(
                    move |bounds, window, _app| {
                        // The layer's own hitbox: the cursor is set on it, and
                        // a grip press captures the pointer on it.
                        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                        let mut state = prepaint_state.borrow_mut();
                        state.viewport = Viewport::new(bounds);
                        state.hitbox = Some(hitbox);
                        bounds
                    },
                    move |_bounds, _prepainted, window, app| {
                        paint(&paint_session, design, &paint_state, window, app);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// The grips under `at` in `session`, if spacing is available.
fn grips_at(
    session: &Rc<RefCell<Session>>,
    design: bool,
    viewport: Viewport,
    at: GPoint<f32>,
) -> Option<SpacingHandle> {
    let session = session.borrow();
    let handles = on_screen(&session, design, viewport);
    hit(&handles, at).cloned()
}

/// A press on a grip grabs it: the canvas must not start a move or a marquee
/// under it. The drag that would set the gap is not here, so nothing is
/// written: the grab is the press's whole effect.
fn on_mouse_down(
    session: &Rc<RefCell<Session>>,
    design: bool,
    state: &Rc<RefCell<SpacingState>>,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let at = point(f32::from(event.position.x), f32::from(event.position.y));
    let (viewport, hitbox) = {
        let state = state.borrow();
        (state.viewport, state.hitbox.clone())
    };
    let Some(grip) = grips_at(session, design, viewport, at) else {
        return;
    };
    state.borrow_mut().grab = Some(grip);
    if let Some(hitbox) = hitbox {
        window.capture_pointer(hitbox.id);
    }
    cx.stop_propagation();
    window.refresh();
}

/// The pointer over a grip asks for that grip's cursor.
fn on_mouse_move(
    session: &Rc<RefCell<Session>>,
    design: bool,
    state: &Rc<RefCell<SpacingState>>,
    event: &MouseMoveEvent,
    window: &mut Window,
) {
    let at = point(f32::from(event.position.x), f32::from(event.position.y));
    let (viewport, hitbox) = {
        let state = state.borrow();
        (state.viewport, state.hitbox.clone())
    };
    let Some(hitbox) = hitbox else {
        return;
    };
    if let Some(grip) = grips_at(session, design, viewport, at) {
        window.set_cursor_style(cursor(&grip), &hitbox);
    }
}

/// The release ends the press. A drag would commit its interaction here.
fn on_mouse_up(state: &Rc<RefCell<SpacingState>>, window: &mut Window, cx: &mut App) {
    if state.borrow_mut().grab.take().is_none() {
        return;
    }
    window.release_pointer();
    cx.stop_propagation();
    window.refresh();
}

/// Draw the grips: a rounded pill per handle, lit under the pointer or while
/// grabbed, with its gap value beside it.
fn paint(
    session: &Rc<RefCell<Session>>,
    design: bool,
    state: &Rc<RefCell<SpacingState>>,
    window: &mut Window,
    app: &mut App,
) {
    let (viewport, grab) = {
        let state = state.borrow();
        (state.viewport, state.grab.clone())
    };
    let handles = {
        let session = session.borrow();
        on_screen(&session, design, viewport)
    };
    if handles.is_empty() {
        return;
    }
    let pointer = window.mouse_position();
    let hovering = hit(&handles, point(f32::from(pointer.x), f32::from(pointer.y)));
    let pink = Hsla::from(rgb(GRIP_HEX));
    let accent = Hsla::from(rgb(theme::tokens_now().accent));
    let clear = pink.alpha(0.0);
    for h in &handles {
        let hot = grab.as_ref() == Some(h) || hovering == Some(h);
        let pill = grip(h);
        if pill.size.width <= px(0.0) || pill.size.height <= px(0.0) {
            continue;
        }
        window.paint_quad(PaintQuad {
            bounds: pill,
            corner_radii: Corners::all(px(GRIP_RADIUS * h.scale)),
            background: if hot { accent } else { pink }.into(),
            border_widths: Default::default(),
            border_color: clear,
            border_style: Default::default(),
        });
        let text = fmt_num(h.value);
        if text.is_empty() {
            continue;
        }
        let line = shape(&text, window, h.scale);
        let at = label(h);
        let height = LABEL_PT * LABEL_LINE * h.scale;
        let (x, y) = if h.vertical {
            (at.x + LABEL_GAP * h.scale, at.y - height / 2.0)
        } else {
            (
                at.x - f32::from(line.width()) / 2.0,
                at.y - LABEL_GAP * h.scale - height,
            )
        };
        let _ = line.paint(
            point(px(x), px(y)),
            px(height),
            TextAlign::Left,
            None,
            window,
            app,
        );
    }
}

/// `text` shaped at a grip's size for `scale`, in white.
fn shape(text: &str, window: &mut Window, scale: f32) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: window.text_style().font(),
        color: Hsla::from(rgb(0xffffff)),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        px(LABEL_PT * scale),
        &[run],
        None,
    )
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;

    /// A document with two `w × h` rectangles side by side, `gap` apart, on
    /// one row: `(doc, [left, right])`.
    fn two_columns(w: f64, h: f64, gap: f64) -> (Document, [figcraft_doc::NodeId; 2]) {
        let mut doc = Document::new("spacing-test");
        let page = doc.first_page().expect("a new document has a page");
        let left = doc
            .create(page, NodeKind::Rectangle, "Left", 0.0, 0.0, w, h)
            .expect("a rectangle can be created on a page");
        let right = doc
            .create(page, NodeKind::Rectangle, "Right", w + gap, 0.0, w, h)
            .expect("a rectangle can be created on a page");
        (doc, [left, right])
    }

    fn horizontal_axis(doc: &Document, ids: &[figcraft_doc::NodeId]) -> Axis {
        figcraft_engine::selection_spacing::selection_spacing(doc, ids)
            .horizontal
            .expect("two columns on one row")
    }

    #[test]
    fn a_grip_shrinks_with_its_space_then_hides() {
        assert_eq!(grip_scale(23.9), None, "too small to show");
        assert_eq!(grip_scale(24.0), Some(0.5), "half size at the threshold");
        assert_eq!(grip_scale(36.0), Some(0.75));
        assert_eq!(grip_scale(48.0), Some(1.0), "full size from here");
        assert_eq!(grip_scale(400.0), Some(1.0), "never larger than full");
    }

    #[test]
    fn the_gap_between_two_columns_is_one_handle() {
        let (doc, [a, b]) = two_columns(50.0, 50.0, 50.0);
        let axis = horizontal_axis(&doc, &[a, b]);
        let view = ViewState::default();
        let out = handles(&doc, &axis, &view, Viewport::empty());
        assert_eq!(out.len(), 1, "one gap, one handle");
        let h = &out[0];
        assert_eq!(h.value, 50.0, "the gap a drag would set");
        assert!(!h.vertical, "a column gap");
        assert_eq!(h.scale, 1.0, "50px of overlap is full size");
        // The camera's own offset is not this test's business: pin the handle
        // to the middle of the gap, not to an absolute screen coordinate.
        let at = |x: f64, y: f64| page_to_screen(&view, Viewport::empty(), x, y);
        assert_eq!(
            h.center.x,
            (at(50.0, 0.0).x + at(100.0, 0.0).x) / 2.0,
            "halfway between the facing edges"
        );
        assert_eq!(h.center.y, at(0.0, 25.0).y, "middle of the shared row");
    }

    #[test]
    fn a_short_overlap_shrinks_the_grip_and_a_shorter_one_hides_it() {
        let (doc, [a, b]) = two_columns(50.0, 30.0, 20.0);
        let axis = horizontal_axis(&doc, &[a, b]);
        let out = handles(&doc, &axis, &ViewState::default(), Viewport::empty());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].scale, 30.0 / 48.0, "30px of overlap");

        let (doc, [a, b]) = two_columns(50.0, 20.0, 20.0);
        let axis = horizontal_axis(&doc, &[a, b]);
        let out = handles(&doc, &axis, &ViewState::default(), Viewport::empty());
        assert!(
            out.is_empty(),
            "below 24px the handle would cover the layers"
        );
    }

    #[test]
    fn no_zoom_means_no_screen_geometry() {
        let (doc, [a, b]) = two_columns(50.0, 50.0, 50.0);
        let axis = horizontal_axis(&doc, &[a, b]);
        let mut view = ViewState {
            zoom: 0.0,
            ..ViewState::default()
        };
        assert!(handles(&doc, &axis, &view, Viewport::empty()).is_empty());
        view.zoom = f64::NAN;
        assert!(handles(&doc, &axis, &view, Viewport::empty()).is_empty());
    }

    #[test]
    fn spacing_needs_the_design_tab_and_the_move_tool() {
        let session = Session::new();
        assert!(!available(&session, false), "not the Design tab");
        assert!(available(&session, true), "Move tool, nothing open");
    }

    #[test]
    fn numbers_are_labeled_like_figcraft() {
        assert_eq!(fmt_num(2.0), "2");
        assert_eq!(fmt_num(1.234), "1.23");
        assert_eq!(fmt_num(f64::NAN), "", "not finite, no text at all");
    }

    // --- the drawing --------------------------------------------------------

    /// A handle at `(100, 80)`, on the axis `vertical` says, at `scale`.
    fn drawn(vertical: bool, scale: f32) -> SpacingHandle {
        SpacingHandle {
            value: 50.0,
            center: point(100.0, 80.0),
            hit: Bounds::centered_at(point(px(100.0), px(80.0)), size(px(24.0), px(10.0))),
            scale,
            vertical,
        }
    }

    /// A viewport for the layer tests: the window's top-left.
    fn window() -> Viewport {
        Viewport {
            origin: point(0.0, 0.0),
            size: (800.0, 600.0),
        }
    }

    #[test]
    fn a_grip_is_a_small_pill_inside_its_press_target() {
        let row = drawn(true, 1.0);
        let pill = grip(&row);
        assert!(
            pill.size.width < row.hit.size.width && pill.size.height < row.hit.size.height,
            "the pill is smaller than the target it is pressed through: {pill:?}"
        );
        assert!(
            pill.size.width > pill.size.height,
            "a row gap's pill lies wide in the band between the rows"
        );
        let column = grip(&drawn(false, 1.0));
        assert!(
            column.size.height > column.size.width,
            "a column gap's pill stands tall between the columns"
        );
        let half = grip(&drawn(true, 0.5));
        assert_eq!(
            f32::from(half.size.width),
            f32::from(pill.size.width) / 2.0,
            "the pill shrinks with the handle"
        );
        assert_eq!(
            f32::from(half.size.height),
            f32::from(pill.size.height) / 2.0
        );
    }

    #[test]
    fn the_value_reads_out_from_the_pill_along_its_axis() {
        let row = drawn(true, 1.0);
        let at = label(&row);
        assert!(
            at.x > row.center.x && at.y == row.center.y,
            "right of a row gap's pill: {at:?}"
        );
        let column = drawn(false, 1.0);
        let at = label(&column);
        assert!(
            at.y < column.center.y && at.x == column.center.x,
            "above a column gap's pill: {at:?}"
        );
        let small = label(&drawn(true, 0.5));
        assert_eq!(
            small.x - row.center.x,
            (label(&row).x - row.center.x) / 2.0,
            "the value moves in with the grip"
        );
    }

    #[test]
    fn no_grips_when_spacing_is_unavailable() {
        let (doc, [a, b]) = two_columns(50.0, 50.0, 50.0);
        let mut session = Session::with_document(doc);
        session.set_selection(vec![a, b]);
        assert_eq!(
            on_screen(&session, true, window()).len(),
            1,
            "one gap, one grip"
        );
        assert!(
            on_screen(&session, false, window()).is_empty(),
            "not the Design tab"
        );
        session.tool.tool = ToolId::Hand;
        assert!(
            on_screen(&session, true, window()).is_empty(),
            "not the Move tool"
        );
    }
}
