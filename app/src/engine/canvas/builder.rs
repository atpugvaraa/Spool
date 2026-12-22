//! Shape builder: the pen and polygon builder.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/builder.rs`, which is the
//! specification:
//!
//! | figcraft (egui) | here (GPUI) |
//! |---|---|
//! | `region_hatch` | [`region_hatch`] |
//! | `builder_overlay` | [`builder_overlay`] |
//! | `clean_poly` | [`clean_poly`] |
//! | `segments` | [`segments`] |
//! | `hatched` | [`hatched`] |
//! | `hatch` | [`super::hatch_lines`] (already ported in `canvas.rs`) |
//!
//! egui's `Painter` is replaced by the canvas's own [`Overlays`], which turns
//! window points into GPUI primitives. The geometry is the same.
//!
//! # Why the contours are cleaned
//!
//! A region's outline is a flattened path: it repeats points, closes back on its
//! first point, and can be a fraction of a pixel thick where a sliver doubles
//! back on itself. Drawn as-is, the tessellator asks for a mitre at every
//! hairpin and divides by a zero normal there, drawing a spike across the whole
//! canvas. [`clean_poly`] drops the repeats and the invisible slivers, and
//! [`segments`] draws the result segment by segment rather than as one joined
//! path, so no join is ever asked for.

use figcraft_engine::shapebuilder::{Arrangement, Region};
use figcraft_engine::Session;
use figcraft_geom::{Affine, Rect};
use gpui::{point, Hsla, Point as GPoint};

use super::{hatch_lines, OverlayView, Overlays, Palette, HATCH_GAP};

/// Width of the lines hatching the hovered and selected regions in vector edit
/// mode (screen px).
const REGION_HATCH_WIDTH: f32 = 1.4;

/// The distance between two window points.
fn distance(a: GPoint<f32>, b: GPoint<f32>) -> f32 {
    (a.x - b.x).hypot(a.y - b.y)
}

/// Vector edit mode: the selected regions and the hovered one hatched in the
/// selection colour, under the segments and points (the engine lays out and
/// clips the lines).
///
/// `view` is page → screen as an affine, with the viewport's top-left added, and
/// the clip is the visible part of the canvas: exactly what egui's painter gave
/// figcraft.
pub(crate) fn region_hatch(session: &Session, ov: &mut Overlays<'_>) {
    let Ok(ds) = session.ds() else { return };
    let (ox, oy) = ds.view.page_to_screen(0.0, 0.0);
    let z = ds.view.zoom;
    let origin = ov.viewport.origin;
    let view = Affine::new([
        z,
        0.0,
        0.0,
        z,
        f64::from(origin.x) + ox,
        f64::from(origin.y) + oy,
    ]);
    let r = ov.viewport.bounds();
    let clip = Rect::new(
        f64::from(f32::from(r.left())),
        f64::from(f32::from(r.top())),
        f64::from(f32::from(r.right())),
        f64::from(f32::from(r.bottom())),
    );
    let lines = session.vector_region_hatch(view, Some(clip));
    let accent = ov.pal.accent;
    for [a, b] in lines {
        ov.line(
            point(a.x as f32, a.y as f32),
            point(b.x as f32, b.y as f32),
            REGION_HATCH_WIDTH,
            accent,
        );
    }
}

/// Shape builder: every region's edges, and the hovered or collected regions
/// hatched (in the danger colour when releasing removes them).
///
/// `overlay` is the engine's published overlay for this frame: figcraft reads
/// the same two fields off `app.session.tool.overlay`.
pub(crate) fn builder_overlay(ov: &mut Overlays<'_>, overlay: &OverlayView, arr: &Arrangement) {
    let pal = ov.pal;
    // Edges read on any fill: a light halo under a thin accent line.
    let halo = Palette::fade(pal.white, 150.0 / 255.0);
    for r in &arr.regions {
        for poly in screen(ov, r) {
            for seg in segments(&poly) {
                ov.line(seg[0], seg[1], 2.5, halo);
                ov.line(seg[0], seg[1], 1.0, pal.accent);
            }
        }
    }
    let col = if overlay.builder_remove {
        pal.danger
    } else {
        pal.accent
    };
    for r in overlay
        .builder_regions
        .iter()
        .filter_map(|i| arr.regions.get(*i))
    {
        let polys = screen(ov, r);
        hatched(ov, &polys, col);
    }
}

/// A region contour in screen space, ready to draw.
fn screen(ov: &Overlays<'_>, r: &Region) -> Vec<Vec<GPoint<f32>>> {
    r.polys
        .iter()
        .filter_map(|poly| clean_poly(poly.iter().map(|p| ov.at(p.x, p.y))))
        .collect()
}

/// A region contour in screen space, ready to draw: non-finite and repeated
/// points dropped (the last point back at the first, the points a sliver
/// doubles back on) and sub-pixel slivers left out, since they're invisible
/// anyway.
pub(crate) fn clean_poly(
    points: impl IntoIterator<Item = GPoint<f32>>,
) -> Option<Vec<GPoint<f32>>> {
    let mut out: Vec<GPoint<f32>> = Vec::new();
    for q in points {
        if !(q.x.is_finite() && q.y.is_finite())
            || out.last().is_some_and(|l| distance(*l, q) < 0.01)
        {
            continue;
        }
        out.push(q);
    }
    if out.len() > 1
        && out
            .first()
            .zip(out.last())
            .is_some_and(|(f, l)| distance(*f, *l) < 0.01)
    {
        out.pop();
    }
    let n = out.len();
    let twice_area: f32 = (0..n)
        .map(|k| out[k].x * out[(k + 1) % n].y - out[(k + 1) % n].x * out[k].y)
        .sum();
    (n > 2 && twice_area.abs() > 0.4).then_some(out)
}

/// A closed polygon as its segments.
///
/// Drawn segment by segment rather than as one closed path: a joined path asks
/// the tessellator for a mitre at every hairpin a region's sliver doubles back
/// on, and a zero-length segment there divides by a zero normal, which draws a
/// spike across the canvas.
fn segments(poly: &[GPoint<f32>]) -> impl Iterator<Item = [GPoint<f32>; 2]> + '_ {
    let n = poly.len();
    (0..n).map(move |k| [poly[k], poly[(k + 1) % n]])
}

/// Polygons hatched and outlined in `col` (an area about to be filled, merged or
/// removed), each line on a light halo so it reads on any fill, even one in
/// `col`.
pub(crate) fn hatched(ov: &mut Overlays<'_>, polys: &[Vec<GPoint<f32>>], col: Hsla) {
    let halo = Palette::fade(ov.pal.white, 200.0 / 255.0);
    for l in hatch_lines(polys, HATCH_GAP) {
        ov.line(l[0], l[1], 3.0, halo);
        ov.line(l[0], l[1], 1.25, col);
    }
    for poly in polys {
        ov.stroke_poly(poly, 4.0, halo, true);
        ov.stroke_poly(poly, 2.0, col, true);
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_contour_loses_the_point_it_closes_back_to() {
        // A square whose flattened contour ends where it started, as kurbo's
        // flatten emits it.
        let sq = vec![
            point(0.0, 0.0),
            point(10.0, 0.0),
            point(10.0, 10.0),
            point(0.0, 10.0),
            point(0.0, 0.0),
        ];
        let out = clean_poly(sq).expect("a square is drawn");
        assert_eq!(
            out,
            vec![
                point(0.0, 0.0),
                point(10.0, 0.0),
                point(10.0, 10.0),
                point(0.0, 10.0)
            ]
        );
    }

    #[test]
    fn repeated_points_and_stray_values_are_dropped() {
        // Triplicated points at the corners are what makes the tessellator
        // divide by a zero normal.
        let poly = vec![
            point(0.0, 0.0),
            point(0.0, 0.0),
            point(0.0, 0.0),
            point(20.0, 0.0),
            point(f32::NAN, 5.0),
            point(20.0, 20.0),
            point(0.0, 20.0),
        ];
        let out = clean_poly(poly).expect("a square is drawn");
        assert_eq!(
            out,
            vec![
                point(0.0, 0.0),
                point(20.0, 0.0),
                point(20.0, 20.0),
                point(0.0, 20.0)
            ]
        );
    }

    #[test]
    fn a_sliver_a_fraction_of_a_pixel_thin_is_left_out() {
        // A sliver region that doubles back on itself: 100 px long, 0.002 px
        // thick, closing back.
        let sliver = vec![
            point(0.0, 0.0),
            point(100.0, 0.0),
            point(100.0, 0.002),
            point(0.0, 0.0),
        ];
        assert!(clean_poly(sliver).is_none());
        // Two points (a doubled-back line without thickness) and a single point
        // aren't areas either.
        assert!(clean_poly(vec![point(0.0, 0.0), point(10.0, 0.0)]).is_none());
        assert!(clean_poly(vec![point(3.0, 4.0)]).is_none());
    }

    #[test]
    fn a_thin_but_visible_region_is_kept() {
        // 2 px wide and 100 px long: thin, but a real area.
        let strip = vec![
            point(0.0, 0.0),
            point(100.0, 0.0),
            point(100.0, 2.0),
            point(0.0, 2.0),
        ];
        let out = clean_poly(strip).expect("a 2 px strip is drawn");
        assert_eq!(out.len(), 4);
    }

    #[test]
    fn a_polygon_is_drawn_as_its_closing_segments() {
        let poly = [point(0.0, 0.0), point(10.0, 0.0), point(10.0, 10.0)];
        let segs: Vec<[GPoint<f32>; 2]> = segments(&poly).collect();
        assert_eq!(
            segs,
            vec![[poly[0], poly[1]], [poly[1], poly[2]], [poly[2], poly[0]]],
            "every edge, including the one closing the contour"
        );
    }
}
