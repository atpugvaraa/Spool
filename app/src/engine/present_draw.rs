//! Present drawing: the helpers the presenter's painter owns.
//!
//! Ported from figcraft's `ui-egui/src/present/draw.rs`, the parts that do not
//! touch egui: the smart-animate resolution, the scissor parts around the
//! detail texture, the device-pixel shift and the view comparison. The drawing
//! itself waits for the presenter's animation and overlay state in Spool's
//! present mode.

use figcraft_geom::{Point, Rect, Vec2};

/// Milliseconds a smart-animate frame may take to build and render, so the
/// transition plays at close to the display's rate with room left for the rest
/// of the frame.
pub const ANIM_FRAME_MS: f64 = 12.0;

/// The lowest fraction of the device resolution a smart-animate frame is
/// rendered at.
pub const ANIM_DETAIL_MIN: f64 = 0.4;

/// The resolution (a fraction of the device's) for the next smart-animate
/// frame, after one at `detail` took `ms`: the rendered area follows the time,
/// so the side scales with its square root towards [`ANIM_FRAME_MS`], never
/// past the device resolution nor below [`ANIM_DETAIL_MIN`]. A frame with no
/// usable time keeps `detail`.
///
/// Only the rasterising shrinks with the resolution: building the in-between
/// screen (matching and tweening the layers) costs the same at any size. When
/// that work alone, or the work left at the floor, is over the budget, the
/// resolution stays at the floor and the frames come less often than the
/// display's rate; the motion still plays in real time, in fewer steps.
pub fn next_anim_detail(detail: f64, ms: f64) -> f64 {
    let detail = if detail.is_finite() {
        detail.clamp(ANIM_DETAIL_MIN, 1.0)
    } else {
        1.0
    };
    if !ms.is_finite() || ms <= 0.0 {
        return detail;
    }
    (detail * (ANIM_FRAME_MS / ms).sqrt()).clamp(ANIM_DETAIL_MIN, 1.0)
}

/// How far `at` is from the nearest device pixel.
pub fn to_pixel(at: Point, ppp: f64) -> Vec2 {
    let at = Vec2::new(at.x, at.y);
    (at * ppp).round() / ppp - at
}

/// `r` at the size of the texture when that holds one pixel per device pixel (its sides round
/// up), so drawn with linear filtering it copies pixels instead of blending neighbours, as the
/// canvas does. Else `r` (a capped texture).
pub fn sized_for(r: Rect, texture: (f32, f32), ppp: f64) -> Rect {
    let size = (f64::from(texture.0) / ppp, f64::from(texture.1) / ppp);
    let over = ((size.0 - r.width()) * ppp, (size.1 - r.height()) * ppp);
    if over.0.min(over.1) > -1e-3 && over.0.max(over.1) < 1.0 {
        Rect::new(r.x0, r.y0, r.x0 + size.0, r.y0 + size.1)
    } else {
        r
    }
}

/// The parts of `clip` outside `hole` (up to four disjoint rectangles; `clip`
/// itself with no hole).
pub fn base_parts(clip: Rect, hole: Option<Rect>) -> Vec<Rect> {
    let Some(h) = hole.filter(|h| is_positive(*h)) else {
        return vec![clip];
    };
    let h = clip.intersect(h);
    if !is_positive(h) {
        return vec![clip];
    }
    [
        Rect::new(clip.x0, clip.y0, clip.x1, h.y0),
        Rect::new(clip.x0, h.y1, clip.x1, clip.y1),
        Rect::new(clip.x0, h.y0, h.x0, h.y1),
        Rect::new(h.x1, h.y0, clip.x1, h.y1),
    ]
    .into_iter()
    .filter(|r| is_positive(*r))
    .collect()
}

/// Whether two views of the page are the same up to the rounding of converting
/// them back from the screen.
pub fn same_view(a: Rect, b: Rect) -> bool {
    const EPS: f64 = 1e-3;
    (a.x0 - b.x0).abs() < EPS
        && (a.y0 - b.y0).abs() < EPS
        && (a.x1 - b.x1).abs() < EPS
        && (a.y1 - b.y1).abs() < EPS
}

/// A rectangle with area: both sides positive.
fn is_positive(r: Rect) -> bool {
    r.width() > 0.0 && r.height() > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(r: Rect) -> f64 {
        r.width() * r.height()
    }

    #[test]
    fn a_frame_at_budget_keeps_its_resolution() {
        assert!((next_anim_detail(0.8, ANIM_FRAME_MS) - 0.8).abs() < 1e-9);
    }

    #[test]
    fn a_slow_frame_lowers_the_resolution_by_the_square_root_of_the_time() {
        let slow = next_anim_detail(0.8, 4.0 * ANIM_FRAME_MS);
        assert!(
            (slow - 0.4).abs() < 1e-9,
            "{slow}: half the side for four times the time"
        );
        assert!(
            next_anim_detail(0.8, 2.0 * ANIM_FRAME_MS) > slow,
            "less time keeps more resolution"
        );
    }

    #[test]
    fn a_fast_frame_never_goes_past_the_device_resolution() {
        assert_eq!(next_anim_detail(0.8, 0.1), 1.0);
        assert_eq!(next_anim_detail(1.0, 0.1), 1.0);
    }

    #[test]
    fn the_resolution_stays_between_the_floor_and_the_device() {
        assert_eq!(next_anim_detail(0.1, ANIM_FRAME_MS), ANIM_DETAIL_MIN);
        assert_eq!(next_anim_detail(5.0, ANIM_FRAME_MS), 1.0);
        assert_eq!(next_anim_detail(0.5, 1e9), ANIM_DETAIL_MIN);
        assert_eq!(next_anim_detail(f64::NAN, ANIM_FRAME_MS), 1.0);
        assert_eq!(next_anim_detail(0.8, f64::NAN), 0.8);
        assert_eq!(next_anim_detail(0.8, 0.0), 0.8);
        assert_eq!(next_anim_detail(0.8, -5.0), 0.8);
    }

    #[test]
    fn a_point_on_the_device_grid_does_not_shift() {
        assert_eq!(to_pixel(Point::new(10.0, 6.0), 2.0), Vec2::ZERO);
    }

    #[test]
    fn a_point_between_device_pixels_shifts_to_the_nearest() {
        let shift = to_pixel(Point::new(10.25, 6.1), 2.0);
        assert!((shift.x - 0.25).abs() < 1e-6, "{}", shift.x);
        assert!((shift.y - -0.1).abs() < 1e-6, "{}", shift.y);
        let p = Vec2::new(10.25, 6.1) + shift;
        assert!(((p * 2.0).round() - p * 2.0).length() < 1e-6);
    }

    #[test]
    fn no_hole_is_the_whole_clip() {
        let clip = Rect::new(0.0, 0.0, 10.0, 8.0);
        assert_eq!(base_parts(clip, None), vec![clip]);
    }

    #[test]
    fn a_hole_outside_the_clip_changes_nothing() {
        let clip = Rect::new(0.0, 0.0, 10.0, 8.0);
        let outside = Rect::new(20.0, 20.0, 30.0, 30.0);
        assert_eq!(base_parts(clip, Some(outside)), vec![clip]);
    }

    #[test]
    fn a_hole_with_no_area_changes_nothing() {
        let clip = Rect::new(0.0, 0.0, 10.0, 8.0);
        let flat = Rect::new(2.0, 2.0, 2.0, 6.0);
        assert_eq!(base_parts(clip, Some(flat)), vec![clip]);
    }

    #[test]
    fn a_hole_covering_the_clip_leaves_nothing_to_draw() {
        let clip = Rect::new(0.0, 0.0, 10.0, 8.0);
        assert!(base_parts(clip, Some(clip)).is_empty());
        assert!(base_parts(clip, Some(Rect::new(-5.0, -5.0, 15.0, 15.0))).is_empty());
    }

    #[test]
    fn the_parts_around_a_hole_are_disjoint_and_cover_the_rest() {
        let clip = Rect::new(0.0, 0.0, 10.0, 8.0);
        let hole = Rect::new(3.0, 2.0, 7.0, 6.0);
        let parts = base_parts(clip, Some(hole));
        assert_eq!(parts.len(), 4, "a hole inside gives four bands");
        for (i, a) in parts.iter().enumerate() {
            assert!(
                !is_positive(a.intersect(hole)),
                "part {i} does not overlap the hole"
            );
            for b in &parts[i + 1..] {
                assert!(
                    !is_positive(a.intersect(*b)),
                    "parts {i} and the next do not overlap"
                );
            }
        }
        let covered: f64 = parts.iter().map(|r| area(*r)).sum();
        assert!(
            (covered - (area(clip) - area(hole))).abs() < 1e-9,
            "{covered} covers the clip minus the hole"
        );
    }

    #[test]
    fn a_hole_on_an_edge_gives_three_bands() {
        let clip = Rect::new(0.0, 0.0, 10.0, 8.0);
        let hole = Rect::new(0.0, 2.0, 4.0, 6.0);
        let parts = base_parts(clip, Some(hole));
        assert_eq!(parts.len(), 3, "the left band has no width");
        let covered: f64 = parts.iter().map(|r| area(*r)).sum();
        assert!((covered - (area(clip) - area(hole))).abs() < 1e-9);
    }

    #[test]
    fn a_texture_at_the_device_size_sets_the_rect() {
        let r = Rect::new(0.0, 0.0, 100.0, 50.0);
        assert_eq!(
            sized_for(r, (200.0, 100.0), 2.0),
            r,
            "exactly one pixel per device pixel"
        );
    }

    #[test]
    fn a_texture_less_than_a_device_pixel_bigger_snaps_the_rect_to_it() {
        let r = Rect::new(10.0, 10.0, 109.6, 59.6);
        let out = sized_for(r, (200.0, 100.0), 2.0);
        assert_eq!(
            (out.x0, out.y0, out.width(), out.height()),
            (10.0, 10.0, 100.0, 50.0)
        );
    }

    #[test]
    fn a_capped_texture_leaves_the_rect_alone() {
        let r = Rect::new(0.0, 0.0, 100.0, 50.0);
        assert_eq!(
            sized_for(r, (100.0, 50.0), 2.0),
            r,
            "the texture is half the device size"
        );
    }

    #[test]
    fn a_view_is_the_same_within_the_rounding_of_the_screen() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(0.0005, -0.0005, 10.0005, 9.9995);
        assert!(same_view(a, b));
        assert!(!same_view(a, Rect::new(0.01, 0.0, 10.0, 10.0)));
    }
}
