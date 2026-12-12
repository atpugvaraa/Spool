//! The interface size (Preferences ▸ Interface size, `pref.uiScale`): how the saved choice becomes
//! the interface's scale factor.
//!
//! The UI draws at `scale factor = zoom × the system's scale`. The size is relative to the system's
//! scale, so it is the zoom itself: 100 % is the system's own size on every screen (native on a
//! Retina Mac too), 125 % a quarter larger. A size above 100 % is held back while the window is too
//! small to lay the interface out at it; the saved choice never changes.
//!
//! Ported from figcraft's `ui-egui/src/ui_scale.rs`: the plan, the sizes and the rounding are the
//! reference's, with GPUI's scale factor in place of egui's `pixels_per_point`.

/// The smallest window, in points, the interface is laid out for: the main window's minimum size.
pub const FIT_POINTS: (f32, f32) = (800.0, 500.0);

/// The zoom factors the interface size setting allows.
const ZOOM_RANGE: (f32, f32) = (0.1, 10.0);

/// What to apply for a saved choice on this screen and window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// The interface scale the runtime applies: the size drawn, relative to the system's scale.
    pub zoom: f32,
    /// Physical pixels per point once drawn (the zoom times the system's scale).
    pub drawn: f32,
    /// The window is too small for the size chosen, so a smaller one is drawn.
    pub limited: bool,
}

/// The plan for `choice` (relative to the system's scale), the system's scale `native` and the
/// window's size in physical pixels `window_px`. An unknown, zero or not finite value reads as no
/// information: a size of 1, a system scale of 1 and a window of any size.
pub fn plan(choice: f64, native: Option<f32>, window_px: Option<(f32, f32)>) -> Plan {
    let native = native.filter(|n| n.is_finite() && *n > 0.0).unwrap_or(1.0);
    let want = Some(choice as f32)
        .filter(|c| c.is_finite() && *c > 0.0)
        .unwrap_or(1.0);
    // The largest zoom at which the window still holds the smallest layout.
    let fit = window_px
        .filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)
        .map(|(w, h)| (w / FIT_POINTS.0).min(h / FIT_POINTS.1) / native);
    // Never below 100 % (or the size asked, when that is smaller): a tiny window doesn't shrink the
    // interface further.
    let zoom = match fit {
        Some(fit) if want > fit => fit.max(want.min(1.0)),
        _ => want,
    }
    .clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
    Plan {
        zoom,
        drawn: zoom * native,
        limited: zoom < want - 0.005,
    }
}

/// A size as the percentage Preferences shows (1.25 → 125).
pub fn percent(scale: f32) -> u32 {
    (scale * 100.0).round().clamp(0.0, 100_000.0) as u32
}

/// The sizes Preferences offers, relative to the system's scale (`pref.uiScale` takes up to 3);
/// the interface size keys step through the same list.
pub const SIZES: [f64; 8] = figcraft_engine::UI_SCALE_SIZES;

