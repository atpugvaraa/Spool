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

use gpui::{point, Bounds, Hsla, Pixels};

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

/// The area of `r`, in square logical pixels.
fn area_of(r: Bounds<Pixels>) -> f32 {
    f32::from(r.size.width) * f32::from(r.size.height)
}
