//! Canvas input: the wheel's zoom and scroll arithmetic, ported from figcraft's
//! `ui-egui/src/canvas/input.rs`.
//!
//! The pointer and key routing itself is inline in [`super::EngineCanvas`]; these are the
//! wheel rules it reads, kept pure so they can be tested without a window.

use std::time::Instant;

use gpui::ScrollDelta;

/// The zoom factor for the opposite direction (Preferences ▸ Invert zoom direction): its
/// reciprocal. A factor that is zero, negative or not finite is left as it is.
pub fn invert_zoom_factor(zoom: f32) -> f32 {
    if zoom.is_finite() && zoom > 0.0 {
        1.0 / zoom
    } else {
        zoom
    }
}

/// Whether a scroll came from a mouse wheel: GPUI reports a wheel in lines and a trackpad in
/// pixels.
pub fn is_mouse_wheel(delta: ScrollDelta) -> bool {
    matches!(delta, ScrollDelta::Lines(_))
}

/// How long a pending click waits before it settles: the platform's double-click time. GPUI
/// exposes no option for it, so egui's default stands.
pub const DOUBLE_CLICK_SECS: f64 = 0.3;

/// The wait state after a frame of a pending click that started at `since` (if any) and is now
/// at `now`: when it began (the first frame starts the clock) and whether the double-click time
/// is over, so it may settle.
pub fn wait_click(since: Option<Instant>, now: Instant) -> (Option<Instant>, bool) {
    let since = since.unwrap_or(now);
    (
        Some(since),
        now.saturating_duration_since(since).as_secs_f64() >= DOUBLE_CLICK_SECS,
    )
}

/// What the pointer and Space are doing, for [`space_role`].
#[derive(Clone, Copy, Debug)]
pub struct SpaceInput {
    /// Space is down.
    pub down: bool,
    /// A button is held on the canvas.
    pub dragging: bool,
    /// The gesture under way moves layers.
    pub moves_layers: bool,
}

/// What Space means while the pointer is busy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceRole {
    /// Space is not held.
    Idle,
    /// Space held with no layer move: the drag pans the view.
    Pan,
    /// Space held while layers are being moved: they stay in their parent.
    Keep,
}

/// What Space means: a held Space pans, unless layers are being moved - then it keeps
/// them in their parent instead.
pub fn space_role(input: SpaceInput) -> SpaceRole {
    match (input.down, input.dragging, input.moves_layers) {
        (false, ..) => SpaceRole::Idle,
        (true, true, true) => SpaceRole::Keep,
        (true, ..) => SpaceRole::Pan,
    }
}

/// Scroll wheel zoom on a mouse wheel's frame: Cmd/Ctrl+wheel (the `zoom` egui carries)
/// becomes a scroll down, across with Shift, and a plain `wheel` becomes the zoom egui gives
/// Cmd/Ctrl+wheel at `speed`. Shift+wheel is left a sideways scroll, and nothing at all is
/// left alone.
pub fn swap_wheel(wheel: (f32, f32), zoom: f32, shift: bool, speed: f32) -> ((f32, f32), f32) {
    if zoom > 0.0 && (zoom - 1.0).abs() > 1e-6 && speed > 0.0 {
        return ((0.0, zoom.ln() / speed), 1.0);
    }
    if !shift && wheel != (0.0, 0.0) {
        return ((0.0, 0.0), (speed * (wheel.0 + wheel.1)).exp());
    }
    (wheel, zoom)
}

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::{point, px};

    #[test]
    fn an_inverted_zoom_is_its_reciprocal() {
        assert_eq!(invert_zoom_factor(2.0), 0.5);
        assert_eq!(invert_zoom_factor(0.5), 2.0);
        assert_eq!(invert_zoom_factor(1.0), 1.0);
        for bad in [0.0, -2.0, f32::INFINITY] {
            assert_eq!(invert_zoom_factor(bad), bad, "{bad} is left as it is");
        }
        assert!(invert_zoom_factor(f32::NAN).is_nan());
    }

    #[test]
    fn a_wheel_comes_in_lines_and_a_trackpad_in_pixels() {
        assert!(is_mouse_wheel(ScrollDelta::Lines(point(0.0, 3.0))));
        assert!(!is_mouse_wheel(ScrollDelta::Pixels(point(
            px(0.0),
            px(3.0)
        ))));
    }

    #[test]
    fn a_pending_click_waits_out_the_double_click_time() {
        let start = Instant::now();
        let (since, ready) = wait_click(None, start);
        assert_eq!(since, Some(start), "the first frame starts the clock");
        assert!(!ready);
        let almost = start + std::time::Duration::from_secs_f64(DOUBLE_CLICK_SECS * 0.9);
        assert_eq!(wait_click(since, almost), (Some(start), false));
        let over = start + std::time::Duration::from_secs_f64(DOUBLE_CLICK_SECS);
        assert_eq!(wait_click(since, over), (Some(start), true));
    }

    #[test]
    fn space_pans_unless_it_is_keeping_moved_layers() {
        let role = |down, dragging, moves_layers| {
            space_role(SpaceInput {
                down,
                dragging,
                moves_layers,
            })
        };
        assert_eq!(role(false, true, true), SpaceRole::Idle, "not held");
        assert_eq!(role(true, false, false), SpaceRole::Pan, "held, no drag");
        assert_eq!(
            role(true, true, false),
            SpaceRole::Pan,
            "a resizing drag pans"
        );
        assert_eq!(
            role(true, true, true),
            SpaceRole::Keep,
            "moving layers keeps them"
        );
    }

    #[test]
    fn the_swap_keeps_the_reference_rates() {
        let speed = 1.0 / 200.0;
        // Cmd/Ctrl+wheel: egui's zoom back into the scroll it came from.
        let (scroll, zoom) = swap_wheel((0.0, 0.0), (speed * 40.0f32).exp(), false, speed);
        assert!((scroll.1 - 40.0).abs() < 1e-3 && scroll.0 == 0.0 && zoom == 1.0);
        // A plain wheel: the zoom egui gives Cmd/Ctrl+wheel.
        let (scroll, zoom) = swap_wheel((0.0, 40.0), 1.0, false, speed);
        assert!(scroll == (0.0, 0.0) && (zoom - (speed * 40.0f32).exp()).abs() < 1e-6);
        // Shift+wheel and nothing at all are left alone.
        assert_eq!(
            swap_wheel((40.0, 0.0), 1.0, true, speed),
            ((40.0, 0.0), 1.0)
        );
        assert_eq!(swap_wheel((0.0, 0.0), 1.0, false, speed), ((0.0, 0.0), 1.0));
    }
}
