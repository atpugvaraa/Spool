//! Canvas background: the page and the infinite backdrop behind it.
//!
//! Ported from figcraft's `ui-egui/src/canvas/background.rs`, which is the
//! specification.
//!
//! # What this layer does
//!
//! The canvas fills its viewport with the page's colour, then blits the render
//! image over it. The render already contains the page colour and its alpha, so
//! painting that colour under it too applies the alpha twice: a 50% page
//! composites to 75%. And a translucent page has nothing behind it to show
//! through. This layer fixes both:
//!
//! - a **transparency grid** is painted behind a translucent page, so its alpha
//!   has something to show;
//! - the page colour is painted only where the render (and, if one was drawn,
//!   the coarse image around it) does not reach.
//!
//! # What is not here
//!
//! figcraft owns the coarse image around the render and paints it from here.
//! Spool's renderer has no surround frame yet, so the surround is geometry: a
//! rect the caller has already painted, which this layer keeps the page colour
//! out of and which the returned bare fraction accounts for.

use gpui::{
    checkerboard, point, px, rgb, Background, Bounds, Corners, Hsla, PaintQuad, Pixels, Window,
};

use crate::theme;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// One repeat of the transparency grid, in logical pixels: two squares across.
pub const TILE: f32 = 16.0;

/// One square of the transparency grid, in logical pixels.
pub const SQUARE: f32 = TILE / 2.0;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// What the background paints, decided before anything is drawn.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// Whether the transparency grid shows: a translucent page needs it.
    pub grid: bool,
    /// Where the page colour is painted: non-overlapping strips that never cover
    /// the rendered page or the coarse image around it.
    pub page: Vec<Bounds<Pixels>>,
    /// The share of the viewport that only the page colour covers, in `0..=1`.
    pub bare: f32,
}

/// The plan for `bounds`: the grid behind a translucent `background`, and the
/// page colour only where neither `rendered` nor `surround` reaches.
pub fn plan(
    bounds: Bounds<Pixels>,
    background: Hsla,
    rendered: Option<Bounds<Pixels>>,
    surround: Option<Bounds<Pixels>>,
) -> Plan {
    let mut page = Vec::new();
    let mut bare = 0.0;
    for area in outside(bounds, rendered) {
        for rest in outside(area, surround) {
            page.push(rest);
            bare += area_of(rest);
        }
    }
    let total = area_of(bounds);
    Plan {
        grid: background.a < 1.0,
        page,
        bare: if total > 0.0 {
            (bare / total).clamp(0.0, 1.0)
        } else {
            0.0
        },
    }
}

/// The parts of `rect` outside `covered`: at most four non-overlapping strips,
/// above, below, left and right of it.
///
/// Everything when nothing is covered, and nothing when `covered` reaches over
/// all of `rect`. A covered rect that merely touches an edge leaves no strip on
/// that side, because a strip of zero width or height is not drawn.
pub fn outside(
    rect: Bounds<Pixels>,
    covered: Option<Bounds<Pixels>>,
) -> impl Iterator<Item = Bounds<Pixels>> {
    let covered = covered
        .map(|c| c.intersect(&rect))
        .filter(|c| !c.is_empty());
    let areas: [Option<Bounds<Pixels>>; 4] = match covered {
        Some(c) => [
            Some(Bounds::from_corners(
                rect.origin,
                point(rect.right(), c.top()),
            )),
            Some(Bounds::from_corners(
                point(rect.left(), c.bottom()),
                rect.bottom_right(),
            )),
            Some(Bounds::from_corners(
                point(rect.left(), c.top()),
                c.bottom_left(),
            )),
            Some(Bounds::from_corners(
                c.top_right(),
                point(rect.right(), c.bottom()),
            )),
        ],
        None => [Some(rect), None, None, None],
    };
    areas.into_iter().flatten().filter(|r| !r.is_empty())
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// Paint the background, and return the share of the viewport that only the
/// page colour covers.
///
/// `rendered` is the render image's rect: it already carries the page colour
/// and its alpha, so the page colour is never painted beneath it. `surround` is
/// the rect of a coarse image around the render that the caller has already
/// painted: it hides the page colour the same way.
pub fn paint(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    background: Hsla,
    rendered: Option<Bounds<Pixels>>,
    surround: Option<Bounds<Pixels>>,
) -> f32 {
    let plan = plan(bounds, background, rendered, surround);
    if plan.grid {
        // GPUI's checkerboard paints one colour over whatever is beneath it,
        // so the other is laid down first: together they are the reference's
        // repeating 2x2 texture.
        window.paint_quad(fill(bounds, hsla(theme::tokens_now().canvas).into()));
        window.paint_quad(fill(
            bounds,
            checkerboard(hsla(theme::tokens_now().panel), SQUARE),
        ));
    }
    for strip in &plan.page {
        window.paint_quad(fill(*strip, background.into()));
    }
    plan.bare
}

/// A square-cornered fill of `bounds` in `background`.
fn fill(bounds: Bounds<Pixels>, background: Background) -> PaintQuad {
    PaintQuad {
        bounds,
        corner_radii: Corners::all(px(0.0)),
        background,
        border_widths: Default::default(),
        border_color: Hsla::default(),
        border_style: Default::default(),
    }
}

/// A theme colour as a GPUI colour.
fn hsla(hex: u32) -> Hsla {
    Hsla::from(rgb(hex))
}

/// The area of `r`, in square logical pixels.
fn area_of(r: Bounds<Pixels>) -> f32 {
    f32::from(r.size.width) * f32::from(r.size.height)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::{point, px, size};

    /// A 100 by 100 canvas at the origin.
    fn canvas() -> Bounds<Pixels> {
        Bounds::new(point(px(0.0), px(0.0)), size(px(100.0), px(100.0)))
    }

    /// A rect from two corners.
    fn rect(x0: f32, y0: f32, x1: f32, y1: f32) -> Bounds<Pixels> {
        Bounds::from_corners(point(px(x0), px(y0)), point(px(x1), px(y1)))
    }

    /// The area of `r`, in square logical pixels.
    fn area(r: Bounds<Pixels>) -> f32 {
        f32::from(r.size.width) * f32::from(r.size.height)
    }

    /// A page colour at `alpha`.
    fn page(alpha: f32) -> Hsla {
        Hsla {
            h: 0.0,
            s: 1.0,
            l: 0.5,
            a: alpha,
        }
    }

    /// The strips are inside the canvas, disjoint from each other and from what
    /// is covered, and together they are exactly the uncovered area.
    fn assert_partition(rendered: Option<Bounds<Pixels>>, surround: Option<Bounds<Pixels>>) {
        let p = plan(canvas(), page(0.5), rendered, surround);
        let covered = rendered
            .map(|r| r.intersect(&canvas()))
            .filter(|r| !r.is_empty());
        let around = surround
            .map(|r| r.intersect(&canvas()))
            .filter(|r| !r.is_empty());
        for (i, strip) in p.page.iter().enumerate() {
            assert!(!strip.is_empty(), "a strip has an area: {strip:?}");
            assert_eq!(
                canvas().intersect(strip),
                *strip,
                "the strip is inside the canvas"
            );
            if let Some(c) = covered {
                assert!(
                    strip.intersect(&c).is_empty(),
                    "no page colour under the render, which already has it"
                );
            }
            if let Some(a) = around {
                assert!(
                    strip.intersect(&a).is_empty(),
                    "no page colour under the coarse image"
                );
            }
            for other in p.page.iter().skip(i + 1) {
                assert!(strip.intersect(other).is_empty(), "strips do not overlap");
            }
        }
        let strips: f32 = p.page.iter().copied().map(area).sum();
        let union = covered.map_or(0.0, area) + around.map_or(0.0, area)
            - covered
                .zip(around)
                .map_or(0.0, |(c, a)| area(c.intersect(&a)));
        assert!(
            (strips - (area(canvas()) - union)).abs() < 1e-3,
            "no uncovered gaps: {strips} against {}",
            area(canvas()) - union
        );
        assert!(
            (p.bare - strips / area(canvas())).abs() < 1e-6,
            "the bare fraction is the page colour's share"
        );
    }

    #[test]
    fn the_strips_partition_exactly_what_the_render_leaves() {
        let renders = [
            None,
            Some(rect(20.0, 20.0, 80.0, 80.0)),
            Some(rect(-20.0, 20.0, 80.0, 80.0)),
            Some(rect(20.0, -20.0, 80.0, 80.0)),
            Some(rect(20.0, 20.0, 120.0, 80.0)),
            Some(rect(20.0, 20.0, 80.0, 120.0)),
            Some(rect(-20.0, -20.0, 80.0, 80.0)),
            Some(canvas()),
            Some(rect(-20.0, -20.0, 120.0, 120.0)),
            Some(rect(200.0, 200.0, 210.0, 210.0)),
            Some(rect(-20.0, 20.0, 0.0, 80.0)),
        ];
        let surrounds = [
            None,
            Some(rect(10.0, 10.0, 90.0, 90.0)),
            Some(canvas()),
            Some(rect(200.0, 200.0, 210.0, 210.0)),
        ];
        for rendered in renders {
            for surround in surrounds {
                assert_partition(rendered, surround);
            }
        }
    }

    #[test]
    fn a_translucent_pages_alpha_is_applied_once() {
        let renders = [
            rect(20.0, 20.0, 80.0, 80.0),
            rect(-20.0, 20.0, 80.0, 80.0),
            rect(20.0, 20.0, 120.0, 80.0),
            canvas(),
            rect(-20.0, -20.0, 120.0, 120.0),
        ];
        for alpha in [0.0, 128.0 / 255.0, 1.0] {
            for rendered in renders {
                let p = plan(canvas(), page(alpha), Some(rendered), None);
                for strip in &p.page {
                    assert!(
                        strip.intersect(&rendered.intersect(&canvas())).is_empty(),
                        "the page colour is never painted under the render"
                    );
                }
            }
        }
    }

    #[test]
    fn the_bare_fraction_is_the_page_colours_share() {
        // The render covers the left half; the coarse image reaches 80 to the right.
        let rendered = Some(rect(0.0, 0.0, 50.0, 100.0));
        let at = Some(rect(-100.0, -100.0, 80.0, 200.0));
        let p = plan(canvas(), page(1.0), rendered, at);
        assert_eq!(
            p.page,
            [rect(80.0, 0.0, 100.0, 100.0)],
            "the page colour only past both"
        );
        assert!((p.bare - 0.2).abs() < 1e-6, "a fifth: {}", p.bare);
        let p = plan(canvas(), page(1.0), rendered, None);
        assert!((p.bare - 0.5).abs() < 1e-6, "half: {}", p.bare);
        let everywhere = Some(rect(-100.0, -100.0, 200.0, 200.0));
        assert_eq!(plan(canvas(), page(1.0), rendered, everywhere).bare, 0.0);
        assert_eq!(plan(canvas(), page(1.0), None, None).bare, 1.0);
        assert_eq!(plan(canvas(), page(1.0), Some(canvas()), None).bare, 0.0);
        let empty = Bounds::new(point(px(0.0), px(0.0)), size(px(0.0), px(0.0)));
        assert_eq!(
            plan(empty, page(1.0), None, None).bare,
            0.0,
            "an empty viewport has no share"
        );
    }

    #[test]
    fn only_a_translucent_page_shows_the_grid() {
        assert!(
            plan(canvas(), page(0.0), None, None).grid,
            "a fully transparent page"
        );
        assert!(
            plan(canvas(), page(0.5), None, None).grid,
            "a half-transparent page"
        );
        assert!(
            !plan(canvas(), page(1.0), None, None).grid,
            "an opaque page hides the grid"
        );
    }

    #[test]
    fn outside_gives_at_most_four_disjoint_strips() {
        // A covered rect in the middle leaves all four sides: above, below, left, right.
        let strips: Vec<_> = outside(canvas(), Some(rect(20.0, 20.0, 80.0, 80.0))).collect();
        assert_eq!(
            strips,
            [
                rect(0.0, 0.0, 100.0, 20.0),
                rect(0.0, 80.0, 100.0, 100.0),
                rect(0.0, 20.0, 20.0, 80.0),
                rect(80.0, 20.0, 100.0, 80.0),
            ]
        );
        // Nothing covered is the rect itself; all covered is nothing.
        assert_eq!(outside(canvas(), None).collect::<Vec<_>>(), [canvas()]);
        assert!(outside(canvas(), Some(canvas())).next().is_none());
        assert!(outside(canvas(), Some(rect(-20.0, -20.0, 120.0, 120.0)))
            .next()
            .is_none());
        // Offscreen and merely edge-touching covers change nothing.
        assert_eq!(
            outside(canvas(), Some(rect(200.0, 200.0, 210.0, 210.0))).collect::<Vec<_>>(),
            [canvas()]
        );
        assert_eq!(
            outside(canvas(), Some(rect(-20.0, 20.0, 0.0, 80.0))).collect::<Vec<_>>(),
            [canvas()]
        );
    }

    #[test]
    fn the_strips_are_in_the_viewports_own_coordinates() {
        let viewport = Bounds::new(point(px(10.0), px(20.0)), size(px(100.0), px(100.0)));
        let rendered = rect(30.0, 40.0, 60.0, 80.0);
        let strips: Vec<_> = outside(viewport, Some(rendered)).collect();
        assert!(
            strips.iter().all(|s| viewport.intersect(s) == *s),
            "a strip never leaves the viewport"
        );
        let sum: f32 = strips.iter().copied().map(area).sum();
        assert!(
            (sum - (area(viewport) - area(rendered))).abs() < 1e-3,
            "the strips are the rest of the viewport"
        );
    }
}
