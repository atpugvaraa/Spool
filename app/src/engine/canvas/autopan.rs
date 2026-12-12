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
