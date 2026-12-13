//! Present drawing: the helpers the presenter's painter owns.
//!
//! Ported from figcraft's `ui-egui/src/present/draw.rs`, the parts that do not
//! touch egui: the smart-animate resolution, the scissor parts around the
//! detail texture, the device-pixel shift and the view comparison. The drawing
//! itself waits for the presenter's animation and overlay state in Spool's
//! present mode.

use std::sync::Arc;

use figcraft_doc::proto::Transition;
use figcraft_geom::{Point, Rect, Vec2};
use gpui::{img, px, AnyElement, IntoElement, ParentElement, RenderImage, Styled};

use super::present_transition::FramePlacement;

/// Milliseconds a smart-animate frame may take to build and render, so the
/// transition plays at close to the display's rate with room left for the rest
/// of the frame.
pub const ANIM_FRAME_MS: f64 = 12.0;

/// How long the hotspot flash after a click on nothing lasts.
pub const FLASH_SECS: f64 = 0.5;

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

/// One frame a transition draws: its rectangle, its opacity and whether it is
/// the outgoing one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FrameDraw {
    /// Where it draws, in screen points.
    pub rect: Rect,
    /// Its opacity, 0 to 1.
    pub alpha: f32,
    /// Whether it is the outgoing frame (else the incoming one).
    pub from: bool,
}

/// The frames a transition draws at eased progress `t`, in drawing order.
///
/// `from_rect` is the outgoing frame's texture, `from_frame_rect` its frame on
/// screen and `to_rect` the incoming frame's; offsets are fractions of each
/// frame's size, as [`super::present_transition::transition_frames`] gives them.
pub fn transition_draws(
    transition: Transition,
    from_rect: Rect,
    from_frame_rect: Rect,
    to_rect: Rect,
    screen: Rect,
    t: f32,
) -> Vec<FrameDraw> {
    let f = super::present_transition::transition_frames(transition, t);
    let shift = |r: Rect, o: (f32, f32)| (r.width() * f64::from(o.0), r.height() * f64::from(o.1));
    let moved =
        |r: Rect, (dx, dy): (f64, f64)| Rect::new(r.x0 + dx, r.y0 + dy, r.x1 + dx, r.y1 + dy);
    let from = FrameDraw {
        rect: moved(from_rect, shift(from_frame_rect, f.from_off)),
        alpha: f.from_alpha,
        from: true,
    };
    let to = FrameDraw {
        rect: moved(to_rect, shift(screen, f.to_off)),
        alpha: f.to_alpha,
        from: false,
    };
    let mut out = Vec::new();
    if f.from_on_top {
        out.push(to);
        if from.alpha > 0.0 {
            out.push(from);
        }
    } else {
        if from.alpha > 0.0 {
            out.push(from);
        }
        out.push(to);
    }
    out
}

/// The frames a transition draws as image elements: the outgoing frame from
/// `from`, the incoming one from `to`, each at its rectangle and opacity. A
/// frame with no image is left out.
pub fn frame_elements(
    draws: &[FrameDraw],
    from: Option<&Arc<RenderImage>>,
    to: Option<&Arc<RenderImage>>,
) -> Vec<AnyElement> {
    draws
        .iter()
        .filter_map(|draw| {
            let image = if draw.from { from } else { to }?;
            let mut element = img(Arc::clone(image))
                .absolute()
                .left(px(draw.rect.x0 as f32))
                .top(px(draw.rect.y0 as f32))
                .w(px(draw.rect.width() as f32))
                .h(px(draw.rect.height() as f32));
            if draw.alpha < 1.0 {
                element = element.opacity(draw.alpha);
            }
            Some(element.into_any_element())
        })
        .collect()
}

/// What an overlay draws at progress `raw`: its frame's rect and opacity, and the
/// alpha of the background behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayDraw {
    /// Where its texture draws, in screen points.
    pub rect: Rect,
    /// Its opacity, 0 to 1.
    pub alpha: f32,
    /// The alpha of the background behind it (the raw progress, not eased).
    pub background_alpha: f32,
}

/// An overlay's draw at progress `raw` with the placement its transition gives:
/// `tex_rect` is its texture's rect on the screen, `texture` that texture's size
/// in pixels, `orect` its layout rect (the transition's offsets are fractions of
/// it) and `ppp` device pixels per point.
pub fn overlay_draw(
    raw: f64,
    placement: FramePlacement,
    tex_rect: Rect,
    texture: (f32, f32),
    ppp: f64,
    orect: Rect,
) -> OverlayDraw {
    let r = sized_for(
        moved(
            tex_rect,
            to_pixel(Point::new(tex_rect.x0, tex_rect.y0), ppp),
        ),
        texture,
        ppp,
    );
    let offset = Vec2::new(
        orect.width() * f64::from(placement.to_off.0),
        orect.height() * f64::from(placement.to_off.1),
    );
    OverlayDraw {
        rect: moved(r, offset),
        alpha: placement.to_alpha,
        background_alpha: raw as f32,
    }
}

/// `r` moved by `v`.
fn moved(r: Rect, v: Vec2) -> Rect {
    Rect::new(r.x0 + v.x, r.y0 + v.y, r.x1 + v.x, r.y1 + v.y)
}

/// `image` with its alpha multiplied by `alpha` (0 to 1): GPUI's image paint takes
/// no tint, so a frame fading in or out is drawn from a faded copy of its pixels.
pub fn faded(image: Arc<RenderImage>, alpha: f32) -> Arc<RenderImage> {
    if alpha >= 1.0 {
        return image;
    }
    let alpha = alpha.clamp(0.0, 1.0);
    let size = image.size(0);
    let (width, height) = (u32::from(size.width), u32::from(size.height));
    let Some(bytes) = image.as_bytes(0) else {
        return image;
    };
    let mut pixels = bytes.to_vec();
    for pixel in pixels.chunks_exact_mut(4) {
        let faded = f32::from(pixel[3]) * alpha;
        pixel[3] = faded.round().clamp(0.0, 255.0) as u8;
    }
    match image::RgbaImage::from_raw(width, height, pixels) {
        Some(buffer) => Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
        None => image,
    }
}

/// The hotspot flash's alphas at `now`: its fill and its stroke. None once the
/// flash is over (it fades out over [`FLASH_SECS`]).
pub fn flash_alphas(flash_until: f64, now: f64) -> Option<(f32, f32)> {
    (now < flash_until).then(|| {
        let a = ((flash_until - now) / FLASH_SECS) as f32;
        (0.25 * a, a)
    })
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
    fn a_move_in_draws_the_incoming_from_the_opposite_edge() {
        use figcraft_doc::proto::Direction;

        let screen = Rect::new(0.0, 0.0, 100.0, 50.0);
        let from_rect = Rect::new(10.0, 10.0, 40.0, 40.0);
        let to_rect = Rect::new(0.0, 0.0, 100.0, 50.0);
        let draws = transition_draws(
            Transition::MoveIn {
                direction: Direction::Left,
            },
            from_rect,
            from_rect,
            to_rect,
            screen,
            0.0,
        );
        assert_eq!(draws.len(), 2);
        assert!(draws[0].from, "the outgoing frame is under");
        assert_eq!(
            draws[1].rect.x0, 100.0,
            "the incoming starts past the right edge"
        );
        assert_eq!(draws[1].alpha, 1.0);
    }

    #[test]
    fn a_move_out_draws_the_outgoing_on_top() {
        use figcraft_doc::proto::Direction;

        let r = Rect::new(0.0, 0.0, 100.0, 50.0);
        let draws = transition_draws(
            Transition::MoveOut {
                direction: Direction::Bottom,
            },
            r,
            r,
            r,
            r,
            0.5,
        );
        assert!(!draws[0].from, "the incoming is under");
        assert!(draws[1].from, "the outgoing is over");
    }

    #[test]
    fn an_instant_skips_the_invisible_outgoing_frame() {
        let r = Rect::new(0.0, 0.0, 100.0, 50.0);
        let draws = transition_draws(Transition::Instant, r, r, r, r, 0.0);
        assert_eq!(draws.len(), 1);
        assert!(!draws[0].from);
        assert_eq!(draws[0].alpha, 1.0);
    }

    /// A one-pixel image, the smallest texture a frame can draw.
    fn image() -> Arc<RenderImage> {
        let buffer = image::RgbaImage::from_raw(1, 1, vec![0, 0, 0, 0]).expect("one pixel");
        Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
    }

    #[test]
    fn a_transition_hands_each_frame_its_own_image() {
        let r = Rect::new(0.0, 0.0, 10.0, 10.0);
        let draws = [
            FrameDraw {
                rect: r,
                alpha: 1.0,
                from: true,
            },
            FrameDraw {
                rect: r,
                alpha: 1.0,
                from: false,
            },
        ];
        let image = image();
        assert_eq!(
            frame_elements(&draws, Some(&image), None).len(),
            1,
            "the incoming frame has no image"
        );
        assert_eq!(frame_elements(&draws, None, Some(&image)).len(), 1);
        assert_eq!(frame_elements(&draws, Some(&image), Some(&image)).len(), 2);
        assert!(frame_elements(&draws, None, None).is_empty());
    }

    #[test]
    fn an_overlay_fades_in_where_its_rect_is() {
        let r = Rect::new(0.0, 0.0, 100.0, 50.0);
        let placement =
            crate::engine::present_transition::transition_frames(Transition::Dissolve, 0.5);
        let draw = overlay_draw(0.5, placement, r, (100.0, 50.0), 1.0, r);
        assert_eq!(draw.rect, r);
        assert_eq!(draw.alpha, 0.5, "a dissolve fades the frame in");
        assert_eq!(draw.background_alpha, 0.5, "the background follows raw");
        let done = overlay_draw(1.0, placement, r, (100.0, 50.0), 1.0, r);
        assert_eq!(done.background_alpha, 1.0);
    }

    #[test]
    fn an_overlay_offsets_by_its_layout_rect() {
        use figcraft_doc::proto::Direction;

        let orect = Rect::new(0.0, 0.0, 100.0, 50.0);
        let tex_rect = Rect::new(10.0, 10.0, 60.0, 40.0);
        let placement = crate::engine::present_transition::transition_frames(
            Transition::MoveIn {
                direction: Direction::Left,
            },
            0.5,
        );
        let draw = overlay_draw(0.5, placement, tex_rect, (50.0, 30.0), 1.0, orect);
        assert_eq!(
            draw.rect.x0,
            tex_rect.x0 + 50.0,
            "the offset is a fraction of the layout rect, not the texture"
        );
        assert_eq!(draw.alpha, 1.0, "a move does not fade");
    }

    #[test]
    fn a_faded_image_scales_its_alpha_and_a_whole_one_is_not_copied() {
        let buffer = image::RgbaImage::from_raw(1, 1, vec![10, 20, 30, 200]).expect("one pixel");
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]));
        let whole = faded(Arc::clone(&image), 1.0);
        assert!(Arc::ptr_eq(&whole, &image), "a whole image is kept");
        let half = faded(image, 0.5);
        assert_eq!(
            half.as_bytes(0),
            Some([10u8, 20, 30, 100].as_slice()),
            "the colour stays, the alpha halves"
        );
    }

    #[test]
    fn the_hotspot_flash_fades_out() {
        assert_eq!(flash_alphas(2.0, 2.5), None, "it is over");
        let (fill, stroke) = flash_alphas(2.0, 1.75).expect("halfway");
        assert!(
            (stroke - 0.5).abs() < 1e-6,
            "half its time is half its alpha"
        );
        assert!(
            (fill - 0.125).abs() < 1e-6,
            "the fill is a quarter of the stroke"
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
