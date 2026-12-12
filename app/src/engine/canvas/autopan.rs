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

use figcraft_engine::{Session, ViewState};
use gpui::Point as GPoint;

use super::{CanvasState, Viewport};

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
