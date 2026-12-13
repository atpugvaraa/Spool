//! Canvas input: the wheel's zoom and scroll arithmetic, ported from figcraft's
//! `ui-egui/src/canvas/input.rs`.
//!
//! The pointer and key routing itself is inline in [`super::EngineCanvas`]; these are the
//! wheel rules it reads, kept pure so they can be tested without a window.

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
