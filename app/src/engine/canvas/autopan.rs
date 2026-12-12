//! Canvas autopan: a drag held near the canvas's edge, or past it, pans the view toward it,
//! steadily while the pointer stays still.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/autopan.rs`, which is the specification.
//! A primary drag that the tool allows pans the view at `40 x (15 - d)` screen px per second,
//! `d` the pointer's distance inside the edge: at most 600 px/s, the same past the edge, and on
//! each axis by its own distance, so a corner pans both ways. The rule is the engine's own
//! [`ViewState::autopan_velocity`]; this layer only decides when it applies and applies it.
//!
//! # The model
//!
//! [`velocity`] turns a pointer and the viewport into the pan speed, [`pan_delta`] turns that
//! speed and a frame's length into the view's move in page units, [`wanted`] says whether the
//! drag under way is one that autopans, and [`Drag`] is the drag as the layer needs to know it.
//! None of them writes the view.
//!
//! # What is not here
//!
//! Dragging a prototype connection past the edge pans in figcraft's `proto_canvas` through the
//! same rule; Spool's prototype editor is `panel_proto_editor`, and its autopan belongs to that
//! layer. The marker's ink hold (`frame_for_ink_hold`) is a different timer.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use figcraft_engine::tools::PointerKind;
use figcraft_engine::{Session, ViewState};
use gpui::{Context, Point as GPoint, Window};

use super::{CanvasState, EngineCanvas, Mods, Viewport};

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// The longest frame the pan counts, in seconds: a stall does not jump the view.
pub const MAX_DT: f64 = 0.1;

/// The drag under way, as the autopan sees it.
///
/// figcraft reads `app.canvas.dragging` and `app.canvas.middle_pan`; Spool keeps the same facts
/// on [`CanvasState`], and `space_pan`, which pans a drag as the middle button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    /// No button is held: nothing autopans.
    None,
    /// A primary drag: [`wanted`] decides whether the tool's gesture autopans.
    Primary,
    /// A pan the user steers, with the middle button or Space held: the pointer may leave the
    /// canvas, and the view follows it rather than the edge.
    Manual,
}

impl Drag {
    /// The drag `canvas` is in.
    pub fn of(canvas: &CanvasState) -> Self {
        if !canvas.dragging {
            Self::None
        } else if canvas.middle_pan.is_some() || canvas.space_pan {
            Self::Manual
        } else {
            Self::Primary
        }
    }
}

/// The speed, in screen px per second (positive right and down), at which the view pans with
/// the pointer at `at`: the engine's own edge rule, [`ViewState::autopan_velocity`], measured
/// from the viewport's top-left corner. Zero outside the zone, capped at the edge.
pub fn velocity(at: GPoint<f32>, viewport: Viewport) -> (f64, f64) {
    ViewState::autopan_velocity(
        f64::from(at.x - viewport.origin.x),
        f64::from(at.y - viewport.origin.y),
        f64::from(viewport.size.0),
        f64::from(viewport.size.1),
    )
}

/// The view centre's move for a frame of `dt` seconds with the pointer at `at`, in page units:
/// the edge velocity over the zoom, exactly [`ViewState::autopan`]'s arithmetic. Pure: the view
/// is read, never written.
pub fn pan_delta(view: &ViewState, at: GPoint<f32>, viewport: Viewport, dt: f64) -> (f64, f64) {
    if !(dt.is_finite() && dt > 0.0) {
        return (0.0, 0.0);
    }
    let (vx, vy) = velocity(at, viewport);
    let zoom = view.zoom.max(1e-6);
    (vx * dt / zoom, vy * dt / zoom)
}

/// Whether the drag under way autopans: a primary drag, with no text or vector being edited and
/// a tool whose gesture allows it (moving layers once past the drag slop, the selection box once
/// it has grown, drawing a shape once it exists, the comment area). Resizing, rotating, panning
/// and the hand tool do not.
pub fn wanted(session: &Session, drag: Drag) -> bool {
    if drag != Drag::Primary {
        return false;
    }
    let Ok(ds) = session.ds() else {
        return false;
    };
    if ds.text_edit.is_some() || ds.vector_edit.is_some() {
        return false;
    }
    session.tool.autopans(ds.view.zoom)
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What one autopan frame did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    /// The view moved.
    pub panned: bool,
    /// The pointer is still in the zone: another frame must follow.
    pub again: bool,
}

/// What the autopan layer remembers between frames.
#[derive(Debug, Default)]
pub struct Autopan {
    /// The pointer's last screen position: a still pointer keeps panning.
    pointer: Option<GPoint<f32>>,
    /// When the last frame ran, for the frame's length.
    last: Option<Instant>,
    /// A next frame is asked for already, so a second is not: GPUI does not coalesce them the
    /// way egui's `request_repaint` does.
    pending: bool,
}

impl Autopan {
    /// A layer that has seen nothing yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The pointer moved to `at`: remember it, because the frames that follow pan with it while
    /// it stays still.
    pub fn pointer(&mut self, at: GPoint<f32>) {
        self.pointer = Some(at);
    }

    /// One frame of `dt` seconds: pan the view when the drag allows it and the pointer is in
    /// the zone.
    ///
    /// The view is the engine's camera, so the move is written where the canvas writes every
    /// pan (its `pan_to`), and the revision says the frame changed.
    pub fn step(
        &mut self,
        session: &Rc<RefCell<Session>>,
        viewport: Viewport,
        drag: Drag,
        dt: f64,
    ) -> Step {
        let Some(at) = self.pointer else {
            return Step::default();
        };
        if !wanted(&session.borrow(), drag) {
            return Step::default();
        }
        let (vx, vy) = velocity(at, viewport);
        if vx == 0.0 && vy == 0.0 {
            return Step::default();
        }
        let mut session = session.borrow_mut();
        let Ok(ds) = session.ds_mut() else {
            return Step::default();
        };
        let (dx, dy) = pan_delta(&ds.view, at, viewport, dt);
        if dx == 0.0 && dy == 0.0 {
            // In the zone but no time passed (the frame that starts a drag): the next one pans.
            return Step {
                panned: false,
                again: true,
            };
        }
        ds.view.cx += dx;
        ds.view.cy += dy;
        ds.revision += 1;
        Step {
            panned: true,
            again: true,
        }
    }

    /// One frame with its length taken from the clock: [`Self::step`] with the time since the
    /// last frame, capped at [`MAX_DT`].
    pub fn frame(
        &mut self,
        session: &Rc<RefCell<Session>>,
        viewport: Viewport,
        drag: Drag,
    ) -> Step {
        self.frame_at(session, viewport, drag, Instant::now())
    }

    /// [`Self::frame`] at a given time, so a test can hand it one.
    fn frame_at(
        &mut self,
        session: &Rc<RefCell<Session>>,
        viewport: Viewport,
        drag: Drag,
        now: Instant,
    ) -> Step {
        let dt = self.last.map_or(0.0, |last| {
            now.saturating_duration_since(last)
                .as_secs_f64()
                .min(MAX_DT)
        });
        self.last = Some(now);
        let step = self.step(session, viewport, drag, dt);
        if !step.again {
            // Nothing more pans: the next drag starts from a fresh clock, not from this gap.
            self.last = None;
        }
        step
    }
}

/// One autopan frame for the canvas: pan the view, feed the pointer back to the tools so the
/// dragged layer, box, shape or connection follows the document point now under it, and ask
/// for the next frame while the pointer stays in the zone.
///
/// The canvas calls this from `EngineCanvas::on_mouse_move` after recording the pointer; it
/// keeps itself running with `on_next_frame`, so a still pointer pans too.
pub fn tick(
    state: &Rc<RefCell<Autopan>>,
    canvas: &mut EngineCanvas,
    window: &mut Window,
    cx: &mut Context<EngineCanvas>,
) -> Step {
    let drag = Drag::of(&canvas.state);
    let step = state
        .borrow_mut()
        .frame(&canvas.session, canvas.viewport, drag);
    if step.panned {
        if let Some(at) = state.borrow().pointer {
            canvas.forward(PointerKind::Move, at, Mods::of(&window.modifiers()), None);
        }
        cx.notify();
    }
    let schedule = {
        let mut autopan = state.borrow_mut();
        let schedule = step.again && !autopan.pending;
        autopan.pending |= schedule;
        schedule
    };
    if schedule {
        let state = Rc::clone(state);
        cx.on_next_frame(window, move |canvas, window, cx| {
            state.borrow_mut().pending = false;
            tick(&state, canvas, window, cx);
        });
    }
    step
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use figcraft_doc::{Document, NodeId, NodeKind};
    use figcraft_engine::tools::{PointerEvent, PointerKind, ToolId};
    use gpui::point;
    use serde_json::json;

    use crate::engine::canvas::{page_to_screen, pointer_event};

    use super::*;

    // --- fixtures -----------------------------------------------------------

    /// A viewport at the window's top-left, 800 x 600.
    fn viewport() -> Viewport {
        Viewport {
            origin: point(0.0, 0.0),
            size: (800.0, 600.0),
        }
    }

    /// A camera fitted to [`viewport`]: the page's origin at its top-left, at 100%.
    fn fitted() -> ViewState {
        ViewState {
            zoom: 1.0,
            vw: 800.0,
            vh: 600.0,
            ..ViewState::default()
        }
    }

    /// A pointer event at page `(x, y)`, through the canvas's own translation.
    fn at_page(view: &ViewState, kind: PointerKind, x: f64, y: f64) -> PointerEvent {
        let vp = viewport();
        let at = page_to_screen(view, vp, x, y);
        pointer_event(view, vp, kind, at, false, false, false, false, false, None)
    }

    /// Send one pointer event at page `(x, y)`.
    fn press(session: &mut Session, kind: PointerKind, x: f64, y: f64) {
        let ev = at_page(&cam(session), kind, x, y);
        session
            .pointer(&ev)
            .expect("a pointer event is not an error");
    }

    /// The session's camera.
    fn cam(session: &Session) -> ViewState {
        session
            .ds()
            .expect("the session has a document")
            .view
            .clone()
    }

    /// A session over a page with one 80 x 60 rectangle at `(40, 30)`.
    fn session_with_rectangle() -> (Session, NodeId) {
        let mut doc = Document::new("autopan-test");
        let page = doc.first_page().expect("a new document has a page");
        let id = doc
            .create(page, NodeKind::Rectangle, "Rect", 40.0, 30.0, 80.0, 60.0)
            .expect("a rectangle can be created on a page");
        (Session::with_document(doc), id)
    }

    /// A session in a primary move past the drag slop: the gesture autopan serves.
    fn moving() -> Rc<RefCell<Session>> {
        let (mut session, _) = session_with_rectangle();
        press(&mut session, PointerKind::Down, 80.0, 60.0);
        press(&mut session, PointerKind::Move, 85.0, 60.0);
        Rc::new(RefCell::new(session))
    }

    /// The view's centre x.
    fn centre(session: &Rc<RefCell<Session>>) -> f64 {
        session
            .borrow()
            .ds()
            .expect("the session has a document")
            .view
            .cx
    }

    // --- the model ----------------------------------------------------------

    /// The engine measures from the viewport's top-left; the canvas has window points. Losing
    /// the origin would drift the zone by wherever the canvas sits.
    #[test]
    fn the_velocity_is_measured_from_the_viewports_top_left() {
        let vp = Viewport {
            origin: point(100.0, 50.0),
            size: (800.0, 600.0),
        };
        let at = point(105.0, 350.0);
        assert_eq!(
            velocity(at, vp),
            ViewState::autopan_velocity(5.0, 300.0, 800.0, 600.0),
            "the engine's rule, for the pointer's place inside the viewport"
        );
        assert_eq!(
            velocity(at, vp),
            (-400.0, 0.0),
            "5 px inside the left edge is 40 x (15 - 5) px/s leftwards"
        );
        // The same window point on a viewport at the window's top-left is 105 px in: outside.
        let at_origin = Viewport {
            origin: point(0.0, 0.0),
            ..vp
        };
        assert_eq!(velocity(at, at_origin), (0.0, 0.0));
    }

    /// The incumbent's curve: 40 px/s per pixel nearer the edge, capped at the edge.
    #[test]
    fn the_speed_falls_from_the_edge_to_the_zone_and_caps_past_it() {
        let vp = viewport();
        let at_x = |x: f32| velocity(point(x, 300.0), vp);
        assert_eq!(at_x(0.0), (-600.0, 0.0), "at the edge: the cap");
        assert_eq!(at_x(5.0), (-400.0, 0.0));
        assert_eq!(at_x(10.0), (-200.0, 0.0));
        assert_eq!(at_x(15.0), (0.0, 0.0), "the zone's inner edge");
        assert_eq!(at_x(20.0), (0.0, 0.0), "outside the zone");
        assert_eq!(at_x(-25.0), (-600.0, 0.0), "past the edge: still the cap");
        assert_eq!(
            at_x(795.0),
            (400.0, 0.0),
            "the right edge pulls the other way"
        );
        assert_eq!(at_x(400.0), (0.0, 0.0), "the middle pulls nowhere");
    }

    /// Each axis is measured on its own, so a corner pans both ways.
    #[test]
    fn a_corner_pulls_on_both_axes() {
        let vp = viewport();
        assert_eq!(
            velocity(point(0.0, 0.0), vp),
            (-600.0, -600.0),
            "the top-left"
        );
        assert_eq!(velocity(point(5.0, 5.0), vp), (-400.0, -400.0));
        assert_eq!(
            velocity(point(795.0, 595.0), vp),
            (400.0, 400.0),
            "the bottom-right"
        );
        assert_eq!(velocity(point(800.0, 600.0), vp), (600.0, 600.0));
        assert_eq!(
            velocity(point(5.0, 300.0), vp),
            (-400.0, 0.0),
            "one edge only"
        );
        assert_eq!(velocity(point(400.0, 5.0), vp), (0.0, -400.0));
    }

    /// The speed is screen px/s; the view moves in page units, so the zoom divides it, exactly
    /// as `ViewState::autopan` does.
    #[test]
    fn the_delta_is_the_engines_pan_over_the_zoom() {
        let vp = viewport();
        let at = point(0.0, 300.0);
        for zoom in [0.5, 1.0, 2.0, 4.0] {
            let view = ViewState {
                zoom,
                vw: 800.0,
                vh: 600.0,
                ..ViewState::default()
            };
            let (dx, dy) = pan_delta(&view, at, vp, 0.25);
            let mut engine = view.clone();
            assert!(
                engine.autopan(0.0, 300.0, 0.25),
                "the engine pans at the edge"
            );
            assert!(
                (dx - engine.cx).abs() < 1e-9 && (dy - engine.cy).abs() < 1e-9,
                "zoom {zoom}: ({dx}, {dy}) against the engine's ({}, {})",
                engine.cx,
                engine.cy
            );
            assert!(
                (dx + 150.0 / zoom).abs() < 1e-9,
                "zoom {zoom}: the same screen speed is {dx} page units"
            );
        }
    }

    /// No time passed, or no usable time, moves nothing.
    #[test]
    fn no_time_pans_nothing() {
        let view = fitted();
        for dt in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                pan_delta(&view, point(0.0, 0.0), viewport(), dt),
                (0.0, 0.0),
                "dt {dt}"
            );
        }
        // A zoom of zero is floored, not divided by.
        let flat = ViewState { zoom: 0.0, ..view };
        let (dx, dy) = pan_delta(&flat, point(0.0, 0.0), viewport(), 0.1);
        assert!(dx.is_finite() && dy.is_finite(), "({dx}, {dy})");
    }

    // --- which gestures autopan ---------------------------------------------

    /// Moving layers autopans only once the drag is past the slop: a press alone is a click.
    #[test]
    fn a_primary_move_autopans_only_once_past_the_slop() {
        let (mut session, _) = session_with_rectangle();
        press(&mut session, PointerKind::Down, 80.0, 60.0);
        assert!(!wanted(&session, Drag::Primary), "no drag yet");
        // 2 page units is under the engine's 3 px slop at 100%.
        press(&mut session, PointerKind::Move, 82.0, 60.0);
        assert!(!wanted(&session, Drag::Primary), "within the slop");
        press(&mut session, PointerKind::Move, 85.0, 60.0);
        assert!(wanted(&session, Drag::Primary), "past the slop");
        assert!(!wanted(&session, Drag::None), "no button held");
        assert!(
            !wanted(&session, Drag::Manual),
            "a pan is steered by the pointer, not the edge"
        );
    }

    /// The selection box autopans once it has grown past the slop.
    #[test]
    fn a_marquee_autopans_once_it_has_grown() {
        let (mut session, _) = session_with_rectangle();
        press(&mut session, PointerKind::Down, 4000.0, 4000.0);
        assert!(!wanted(&session, Drag::Primary), "no box yet");
        press(&mut session, PointerKind::Move, 4002.0, 4000.0);
        assert!(!wanted(&session, Drag::Primary), "a box under the slop");
        press(&mut session, PointerKind::Move, 4010.0, 4000.0);
        assert!(wanted(&session, Drag::Primary), "a grown box");
    }

    /// Drawing autopans once the shape under the pointer exists.
    #[test]
    fn drawing_autopans_once_the_shape_exists() {
        let (mut session, _) = session_with_rectangle();
        session.set_tool(ToolId::Rectangle);
        press(&mut session, PointerKind::Down, 500.0, 500.0);
        assert!(!wanted(&session, Drag::Primary), "nothing drawn yet");
        press(&mut session, PointerKind::Move, 520.0, 520.0);
        assert!(wanted(&session, Drag::Primary), "the shape exists");
    }

    /// Resizing is aimed at a handle, not the edge: it never autopans.
    #[test]
    fn resizing_never_autopans() {
        let (mut session, rect) = session_with_rectangle();
        session.set_selection(vec![rect]);
        // The selection box's top-left corner handle.
        press(&mut session, PointerKind::Down, 40.0, 30.0);
        assert!(!wanted(&session, Drag::Primary), "a resize does not pan");
        press(&mut session, PointerKind::Move, 30.0, 20.0);
        assert!(!wanted(&session, Drag::Primary), "nor while it moves");
    }

    /// Text editing stops the pan even with an autopanning drag under way.
    #[test]
    fn editing_text_stops_the_autopan() {
        let (mut session, _) = session_with_rectangle();
        // A move under way that would autopan...
        press(&mut session, PointerKind::Down, 80.0, 60.0);
        press(&mut session, PointerKind::Move, 85.0, 60.0);
        assert!(wanted(&session, Drag::Primary));
        // ...stops when text editing begins: the gesture is still the moved move.
        let page = session.page().expect("the session has a page");
        let text = session
            .doc_mut()
            .expect("the session has a document")
            .create(
                page,
                NodeKind::Text(figcraft_doc::Shared::new(figcraft_doc::TextData::default())),
                "Text",
                0.0,
                0.0,
                200.0,
                40.0,
            )
            .expect("a text layer can be created");
        session
            .execute("text.edit.begin", &json!({ "id": text }))
            .expect("text editing begins");
        assert!(
            session.ds().expect("a document").text_edit.is_some(),
            "the session is editing text"
        );
        assert!(
            !wanted(&session, Drag::Primary),
            "a drag does not pan while text is edited"
        );
    }

    /// The drag the canvas is in decides between a primary drag, a steered pan and none.
    #[test]
    fn the_drag_kind_is_read_from_the_canvas_state() {
        let mut state = CanvasState::default();
        assert_eq!(Drag::of(&state), Drag::None, "no button held");
        state.dragging = true;
        assert_eq!(Drag::of(&state), Drag::Primary);
        state.middle_pan = Some((point(0.0, 0.0), 0.0, 0.0));
        assert_eq!(Drag::of(&state), Drag::Manual, "a middle-button pan");
        state.middle_pan = None;
        state.space_pan = true;
        assert_eq!(Drag::of(&state), Drag::Manual, "Space pans a drag");
        state.dragging = false;
        assert_eq!(
            Drag::of(&state),
            Drag::None,
            "a held Space with no drag is no drag"
        );
    }

    // --- the layer ----------------------------------------------------------

    /// A frame in the zone pans the view and says the canvas changed.
    #[test]
    fn a_step_pans_and_repaints_with_the_pointer_in_the_zone() {
        let session = moving();
        let mut autopan = Autopan::new();
        autopan.pointer(point(5.0, 300.0));
        let before = centre(&session);
        let revision = session.borrow().ds().expect("a document").revision;
        let step = autopan.step(&session, viewport(), Drag::Primary, 0.1);
        assert_eq!(
            step,
            Step {
                panned: true,
                again: true
            }
        );
        // 400 screen px/s left for 0.1 s, at 100%: 40 page units.
        assert!((centre(&session) - before + 40.0).abs() < 1e-9);
        assert_eq!(
            session.borrow().ds().expect("a document").revision,
            revision + 1,
            "the canvas is told to repaint"
        );
    }

    /// In the zone but with no time behind it, the frame pans nothing and asks for the next.
    #[test]
    fn a_step_with_no_time_yet_asks_for_another_frame() {
        let session = moving();
        let mut autopan = Autopan::new();
        autopan.pointer(point(5.0, 300.0));
        let before = centre(&session);
        assert_eq!(
            autopan.step(&session, viewport(), Drag::Primary, 0.0),
            Step {
                panned: false,
                again: true
            },
            "in the zone but no time passed: the next frame pans"
        );
        assert_eq!(centre(&session), before);
    }

    /// Without a pointer, an edge, or an autopanning drag, no frame is asked for.
    #[test]
    fn a_step_that_cannot_pan_asks_for_no_more_frames() {
        let session = moving();
        let mut autopan = Autopan::new();
        let before = centre(&session);
        // No pointer seen yet.
        assert_eq!(
            autopan.step(&session, viewport(), Drag::Primary, 0.1),
            Step::default()
        );
        // In the middle: no edge to pull toward.
        autopan.pointer(point(400.0, 300.0));
        assert_eq!(
            autopan.step(&session, viewport(), Drag::Primary, 0.1),
            Step::default()
        );
        // At the edge, but the drag is not one that autopans.
        autopan.pointer(point(0.0, 300.0));
        assert_eq!(
            autopan.step(&session, viewport(), Drag::Manual, 0.1),
            Step::default()
        );
        assert_eq!(centre(&session), before, "nothing moved the view");
    }

    /// The pointer is fed once; every following frame pans with it while it stays put.
    #[test]
    fn a_still_pointer_keeps_panning_frame_after_frame() {
        let session = moving();
        let mut autopan = Autopan::new();
        autopan.pointer(point(5.0, 300.0));
        let t0 = Instant::now();
        assert_eq!(
            autopan.frame_at(&session, viewport(), Drag::Primary, t0),
            Step {
                panned: false,
                again: true
            },
            "the first frame has no time behind it"
        );
        let first = centre(&session);
        let second = autopan.frame_at(
            &session,
            viewport(),
            Drag::Primary,
            t0 + Duration::from_millis(50),
        );
        assert!(second.panned && second.again);
        let second_centre = centre(&session);
        assert!(
            second_centre < first,
            "the view panned left: {second_centre} against {first}"
        );
        let third = autopan.frame_at(
            &session,
            viewport(),
            Drag::Primary,
            t0 + Duration::from_millis(100),
        );
        assert!(third.panned, "the pointer never moved, and it pans again");
        assert!(centre(&session) < second_centre);
    }

    /// A stall is capped: ten seconds of no frames does not jump the view ten seconds' worth.
    #[test]
    fn a_long_frame_is_capped_at_max_dt() {
        let session = moving();
        let mut autopan = Autopan::new();
        autopan.pointer(point(0.0, 300.0)); // 600 screen px/s leftwards.
        let t0 = Instant::now();
        autopan.frame_at(&session, viewport(), Drag::Primary, t0);
        let before = centre(&session);
        autopan.frame_at(
            &session,
            viewport(),
            Drag::Primary,
            t0 + Duration::from_secs(10),
        );
        let after_stall = centre(&session);
        assert!(
            ((before - after_stall) - 600.0 * MAX_DT).abs() < 1e-9,
            "a 10 s stall counted {} page units, not the cap's {}",
            before - after_stall,
            600.0 * MAX_DT
        );
        // A frame under the cap counts its own length.
        autopan.frame_at(
            &session,
            viewport(),
            Drag::Primary,
            t0 + Duration::from_secs(10) + Duration::from_millis(50),
        );
        assert!(
            ((after_stall - centre(&session)) - 600.0 * 0.05).abs() < 1e-9,
            "a 50 ms frame counted {}",
            after_stall - centre(&session)
        );
    }

    /// Leaving the zone ends the run: the next one starts from a fresh clock, not the gap.
    #[test]
    fn a_frame_out_of_the_zone_restarts_the_clock() {
        let session = moving();
        let mut autopan = Autopan::new();
        let before = centre(&session);
        autopan.pointer(point(400.0, 300.0)); // the middle: no pan.
        let t0 = Instant::now();
        assert_eq!(
            autopan.frame_at(&session, viewport(), Drag::Primary, t0),
            Step::default()
        );
        // Back in the zone after a long gap: the gap is not a jump.
        autopan.pointer(point(0.0, 300.0));
        assert_eq!(
            autopan.frame_at(
                &session,
                viewport(),
                Drag::Primary,
                t0 + Duration::from_secs(5)
            ),
            Step {
                panned: false,
                again: true
            },
            "the first frame back counts no time"
        );
        assert_eq!(centre(&session), before);
    }
}
