//! Cutting a nested frame's layout grids to the outline of each frame that clips it, as the page
//! is drawn: rounded, bevelled, concave and notched corners and rotated frames included.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/grid_clip.rs`, which is the specification.
//! egui clips only to rectangles and fills only convex shapes, so the reference splits an
//! outline into convex pieces (horizontal trapezoids between its vertices) and cuts every grid
//! line and band against them. GPUI has the same limits, so the same pieces are used here.
//!
//! # The GPUI difference
//!
//! The reference fills a cut band as one mesh whose vertices carry the colour, smoothed along
//! its outside by a `feather`-wide fade to transparent. A GPUI path is filled in one flat colour
//! and has no colour per vertex, so [`band_path`] fills every convex piece as one path (the
//! pieces still show no seam where they meet, the reason the reference used one mesh) and the
//! fade is approximated by the rasteriser's antialiasing along the path's outline. [`uncovered`]
//! is the span subtraction that trimmed that fade; there is no fade here to trim.
//!
//! # Mounting
//!
//! [`all_layout_grids`] is the reference's `all_layout_grids`: every visible layer with layout
//! grids under `boards`, nested ones too, each cut to the outlines of the frames that clip it.
//! The canvas's overlay painting replaces its per-board `paint_layout_grids` loop with:
//!
//! ```ignore
//! let shown: Vec<NodeId> = boards(doc, s.page)
//!     .into_iter()
//!     .filter(|c| s.focus.is_none_or(|f| f == *c))
//!     .collect();
//! if view.layout_grids {
//!     grid_clip::all_layout_grids(ov, doc, &shown, s.view.zoom);
//! }
//! ```

use figcraft_doc::{Document, Node, NodeId};
use figcraft_geom::{kurbo::PathEl, BezPath, Point, Rect};
use gpui::{point, px, Hsla, Path, PathBuilder, Pixels, Point as GPoint};

use super::overlays::grid_frames;
use super::{engine_color, Overlays, LINE_PX};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The most outline edges split into pieces; past it the outline's box stands in.
const MAX_EDGES: usize = 2_000;

/// How close two screen coordinates are to count as one (points).
const SAME: f32 = 1e-3;

// ---------------------------------------------------------------------------
// An outline as convex pieces
// ---------------------------------------------------------------------------

/// An area as disjoint convex pieces (page coordinates), each with its box.
pub(super) struct ClipArea(Vec<(Vec<Point>, Rect)>);

impl ClipArea {
    /// The area inside closed outline `path` (even-odd), flattened to within `tolerance`.
    pub(super) fn of(path: &BezPath, tolerance: f64) -> Self {
        let edges = edges(path, tolerance);
        if edges.len() > MAX_EDGES {
            let b = figcraft_geom::Shape::bounding_box(path);
            return Self(vec![(
                vec![
                    Point::new(b.x0, b.y0),
                    Point::new(b.x1, b.y0),
                    Point::new(b.x1, b.y1),
                    Point::new(b.x0, b.y1),
                ],
                b,
            )]);
        }
        let mut ys: Vec<f64> = edges
            .iter()
            .flat_map(|(a, b)| [a.y, b.y])
            .filter(|y| y.is_finite())
            .collect();
        ys.sort_by(f64::total_cmp);
        // Heights apart by rounding only (a circle's flattened points) are one: a strip between
        // them would have no area.
        let same = tolerance.abs() * 1e-3;
        ys.dedup_by(|b, a| *b - *a <= same);
        let mut pieces = Vec::new();
        for w in ys.windows(2) {
            let (y0, y1) = (w[0], w[1]);
            let ym = (y0 + y1) / 2.0;
            let x_at =
                |(a, b): &(Point, Point), y: f64| a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
            let mut across: Vec<(f64, f64, f64)> = edges
                .iter()
                .filter(|(a, b)| a.y.min(b.y) <= ym && a.y.max(b.y) > ym)
                .map(|e| (x_at(e, ym), x_at(e, y0), x_at(e, y1)))
                .collect();
            across.sort_by(|p, q| p.0.total_cmp(&q.0));
            for pair in across.chunks_exact(2) {
                let (l, r) = (pair[0], pair[1]);
                let quad = vec![
                    Point::new(l.1, y0),
                    Point::new(r.1, y0),
                    Point::new(r.2, y1),
                    Point::new(l.2, y1),
                ];
                let b = figcraft_geom::points_bounds(quad.iter().copied()).unwrap_or_default();
                pieces.push((quad, b));
            }
        }
        Self(pieces)
    }

    /// The parts of segment `a`–`b` inside the area, each drawn once: a line along the side two
    /// pieces share lies in both, and drawn from each it would show darker.
    pub(super) fn segment(&self, a: Point, b: Point) -> Vec<(Point, Point)> {
        let sb = Rect::from_points(a, b);
        let mut spans: Vec<(f64, f64)> = self
            .0
            .iter()
            .filter(|(_, pb)| overlaps(*pb, sb))
            .filter_map(|(piece, _)| {
                let (mut t0, mut t1) = (0.0f64, 1.0f64);
                let s = orientation(piece);
                for (e0, e1) in sides(piece) {
                    // Inside where s × cross(e1 - e0, p - e0) ≥ 0, linear in t along the segment.
                    let f0 = s * (e1 - e0).cross(a - e0);
                    let f1 = s * (e1 - e0).cross(b - e0);
                    if f0 < 0.0 && f1 < 0.0 {
                        return None;
                    }
                    if f0 < 0.0 {
                        t0 = t0.max(f0 / (f0 - f1));
                    } else if f1 < 0.0 {
                        t1 = t1.min(f0 / (f0 - f1));
                    }
                }
                (t1 > t0).then_some((t0, t1))
            })
            .collect();
        spans.sort_by(|p, q| p.0.total_cmp(&q.0));
        let mut merged: Vec<(f64, f64)> = Vec::with_capacity(spans.len());
        for (t0, t1) in spans {
            match merged.last_mut() {
                Some(last) if t0 <= last.1 + 1e-9 => last.1 = last.1.max(t1),
                _ => merged.push((t0, t1)),
            }
        }
        merged
            .into_iter()
            .map(|(t0, t1)| (a.lerp(b, t0), a.lerp(b, t1)))
            .collect()
    }

    /// The parts of convex polygon `poly` inside the area, each convex.
    pub(super) fn polygon(&self, poly: &[Point]) -> Vec<Vec<Point>> {
        let Some(pb) = figcraft_geom::points_bounds(poly.iter().copied()) else {
            return vec![];
        };
        self.0
            .iter()
            .filter(|(_, b)| overlaps(*b, pb))
            .filter_map(|(piece, _)| {
                let s = orientation(piece);
                let mut out = poly.to_vec();
                for (e0, e1) in sides(piece) {
                    if out.is_empty() {
                        break;
                    }
                    let inside = |p: Point| s * (e1 - e0).cross(p - e0);
                    let mut next = Vec::with_capacity(out.len() + 1);
                    for (i, &p) in out.iter().enumerate() {
                        let q = out[(i + 1) % out.len()];
                        let (fp, fq) = (inside(p), inside(q));
                        if fp >= 0.0 {
                            next.push(p);
                        }
                        if (fp >= 0.0) != (fq >= 0.0) {
                            next.push(p.lerp(q, fp / (fp - fq)));
                        }
                    }
                    out = next;
                }
                // A part with no area (where the polygon's side runs along a strip's) has nothing
                // to fill, and its edges would be smoothed across the parts beside it.
                let size = pb.width() + pb.height();
                (out.len() >= 3 && area(&out) > 1e-9 * size * size).then_some(out)
            })
            .collect()
    }
}

/// A polygon's area, whichever way it winds.
pub(super) fn area(poly: &[Point]) -> f64 {
    sides(poly)
        .map(|(a, b)| a.to_vec2().cross(b.to_vec2()))
        .sum::<f64>()
        .abs()
        / 2.0
}

/// The outline's straight edges (closed per subpath), horizontal ones left out.
fn edges(path: &BezPath, tolerance: f64) -> Vec<(Point, Point)> {
    let mut out = Vec::new();
    let (mut start, mut last) = (Point::ZERO, Point::ZERO);
    let push = |a: Point, b: Point, out: &mut Vec<(Point, Point)>| {
        if a.y != b.y {
            out.push((a, b));
        }
    };
    figcraft_geom::kurbo::flatten(path.iter(), tolerance, |el| match el {
        PathEl::MoveTo(p) => {
            push(last, start, &mut out);
            (start, last) = (p, p);
        }
        PathEl::LineTo(p) => {
            push(last, p, &mut out);
            last = p;
        }
        PathEl::ClosePath => {
            push(last, start, &mut out);
            last = start;
        }
        _ => {}
    });
    push(last, start, &mut out);
    out
}

/// The polygon's sides, the last back to the first.
fn sides(poly: &[Point]) -> impl Iterator<Item = (Point, Point)> + '_ {
    poly.iter()
        .enumerate()
        .map(|(i, p)| (*p, poly[(i + 1) % poly.len()]))
}

/// 1 when the polygon winds so its inside is left of each side (positive cross product), else -1.
fn orientation(poly: &[Point]) -> f64 {
    let area: f64 = sides(poly)
        .map(|(a, b)| a.to_vec2().cross(b.to_vec2()))
        .sum();
    if area >= 0.0 {
        1.0
    } else {
        -1.0
    }
}

fn overlaps(a: Rect, b: Rect) -> bool {
    a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1
}

// ---------------------------------------------------------------------------
// A cut band
// ---------------------------------------------------------------------------

/// One fill path over the convex `pieces` of a cut band (screen points), or `None` when every
/// piece has no area.
///
/// The pieces are added to a single fill path, so the seam the reference's one mesh avoided does
/// not come back between them. The reference also fades the band's outside over a `feather`
/// width; a GPUI path carries one flat colour for the whole path, so that fade is approximated
/// by the rasteriser's antialiasing along the path's outline instead.
pub(super) fn band_path(pieces: &[Vec<GPoint<f32>>]) -> Option<Path<Pixels>> {
    let mut path: Option<PathBuilder> = None;
    for p in pieces {
        // Pieces with no area fill nothing and would only add edges beside their neighbours.
        if p.len() < 3 || screen_area(p) <= f64::from(SAME * SAME) {
            continue;
        }
        let points: Vec<GPoint<Pixels>> = p.iter().map(|q| point(px(q.x), px(q.y))).collect();
        path.get_or_insert_with(PathBuilder::fill)
            .add_polygon(&points, true);
    }
    path.and_then(|p| p.build().ok())
}

/// [`band_path`], painted in `color`.
///
/// The canvas's painter fills one polygon per call, and a band must fill as one path, so the
/// path goes to the window directly.
pub(super) fn band(ov: &mut Overlays<'_>, pieces: &[Vec<GPoint<f32>>], color: Hsla) {
    let Some(path) = band_path(pieces) else {
        return;
    };
    ov.window.paint_path(path, color);
}

/// A screen polygon's area, measured from its first point in f64 so a small piece far from the
/// origin keeps its area.
pub(super) fn screen_area(p: &[GPoint<f32>]) -> f64 {
    let Some(o) = p.first() else { return 0.0 };
    let rel = |q: &GPoint<f32>| (f64::from(q.x - o.x), f64::from(q.y - o.y));
    (0..p.len())
        .map(|i| (rel(&p[i]), rel(&p[(i + 1) % p.len()])))
        .map(|(a, b)| a.0 * b.1 - a.1 * b.0)
        .sum::<f64>()
        .abs()
        / 2.0
}

/// The parts of span `s` that none of `cover` covers.
///
/// The reference uses it to fade a band's horizontal edges only where no piece on the other side
/// meets them. A flat-coloured GPUI path has no fade, so nothing trims with it yet; it is kept as
/// the port of the reference's span subtraction.
#[expect(
    dead_code,
    reason = "the fade it trims cannot be drawn by a flat-coloured GPUI path"
)]
pub(super) fn uncovered(s: (f32, f32), cover: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let mut cover: Vec<(f32, f32)> = cover
        .iter()
        .filter(|c| c.1 > s.0 && c.0 < s.1)
        .copied()
        .collect();
    cover.sort_by(|p, q| p.0.total_cmp(&q.0));
    let mut out = Vec::new();
    let mut at = s.0;
    for (c0, c1) in cover {
        if c0 > at + SAME {
            out.push((at, c0));
        }
        at = at.max(c1);
    }
    if s.1 > at + SAME {
        out.push((at, s.1));
    }
    out
}

// ---------------------------------------------------------------------------
// The document side
// ---------------------------------------------------------------------------

/// How far an outline may be from its curve, in page units: a quarter of a screen point, so a
/// rounded corner follows its frame at every zoom.
pub(super) fn tolerance(zoom: f64) -> f64 {
    if zoom.is_finite() && zoom > 0.0 {
        (0.25 / zoom).max(1e-6)
    } else {
        0.25
    }
}

/// The outlines of the frames above layer `c` that clip its content and cut into what its grids
/// cover (one that holds it whole changes nothing and is left out); `None` when one leaves it
/// nothing. What the grids cover is the frame's box and every visible band, since fixed-size
/// columns and rows can reach past the frame.
pub(super) fn clip_areas(doc: &Document, c: NodeId, tolerance: f64) -> Option<Vec<ClipArea>> {
    let n = doc.node(c)?;
    let w = doc.world_transform(c);
    let covered = n
        .grids
        .iter()
        .filter(|g| g.visible)
        .flat_map(|g| figcraft_layout::grid_lines(g, n.width, n.height))
        .fold(Rect::new(0.0, 0.0, n.width, n.height), |b, r| {
            b.union(r.abs())
        });
    let quad: Vec<Point> = [
        (covered.x0, covered.y0),
        (covered.x1, covered.y0),
        (covered.x1, covered.y1),
        (covered.x0, covered.y1),
    ]
    .iter()
    .map(|(x, y)| w * Point::new(*x, *y))
    .collect();
    let whole = area(&quad);
    let mut out = Vec::new();
    for a in doc
        .ancestors(c)
        .into_iter()
        .filter_map(|a| doc.node(a))
        .filter(|a| a.clip && a.kind.is_frame_like())
    {
        let Some(mut p) = figcraft_doc::geometry::shape_path(a) else {
            continue;
        };
        p.apply_affine(doc.world_transform(a.id));
        let outline = ClipArea::of(&p, tolerance);
        let kept: f64 = outline.polygon(&quad).iter().map(|q| area(q)).sum();
        if whole > 0.0 && kept <= 0.0 {
            return None;
        }
        if kept < whole * (1.0 - 1e-9) {
            out.push(outline);
        }
    }
    Some(out)
}

/// The layout grids of every visible layer with grids under `boards`, nested ones too, each cut
/// to the outlines of the frames that clip it; off-screen layers and layers turned off 0° draw
/// none.
pub(super) fn all_layout_grids(
    ov: &mut Overlays<'_>,
    doc: &Document,
    boards: &[NodeId],
    zoom: f64,
) {
    // Outlines are followed to within a quarter of a screen point.
    let tolerance = tolerance(zoom);
    for c in grid_frames(doc, boards) {
        let Some(n) = doc.node(c) else { continue };
        let Some(b) = doc.world_bounds(c) else {
            continue;
        };
        let on_screen = ov.rect(b.x0, b.y0, b.x1, b.y1);
        if !on_screen.intersects(&ov.viewport.bounds()) || !figcraft_layout::grids_shown(doc, c) {
            continue;
        }
        if let Some(areas) = clip_areas(doc, c, tolerance) {
            layout_grids(ov, doc, c, n, &areas);
        }
    }
}

/// The layout grids of frame `c` (`n`), cut to every area in `clip`.
pub(super) fn layout_grids(
    ov: &mut Overlays<'_>,
    doc: &Document,
    c: NodeId,
    n: &Node,
    clip: &[ClipArea],
) {
    let w = doc.world_transform(c);
    for g in n.grids.iter().filter(|g| g.visible) {
        let col = engine_color(g.color);
        let outlined = figcraft_layout::grid_outlined(g);
        for r in figcraft_layout::grid_lines(g, n.width, n.height) {
            if g.kind == figcraft_doc::GridKind::Grid {
                draw_line(
                    ov,
                    clip,
                    w * Point::new(r.x0, r.y0),
                    w * Point::new(r.x1, r.y1),
                    col,
                );
            } else if clip.is_empty() {
                let band = ov.rect(r.x0, r.y0, r.x1, r.y1);
                if outlined {
                    // Opaque columns and rows: their edges only, so the artwork stays visible.
                    ov.stroke_box(band, LINE_PX, col);
                } else {
                    ov.fill(band, col);
                }
            } else if outlined {
                let corners = band_corners(r);
                for i in 0..4 {
                    draw_line(ov, clip, w * corners[i], w * corners[(i + 1) % 4], col);
                }
            } else {
                let parts = cut_polygon(clip, &band_corners(r).map(|p| w * p));
                let pieces: Vec<Vec<GPoint<f32>>> = parts
                    .into_iter()
                    .map(|p| p.into_iter().map(|q| ov.at(q.x, q.y)).collect())
                    .collect();
                band(ov, &pieces, col);
            }
        }
    }
}

/// A line in the frame's coordinates, cut to every clip area and drawn.
fn draw_line(ov: &mut Overlays<'_>, clip: &[ClipArea], a: Point, b: Point, col: Hsla) {
    for (a, b) in cut_segment(clip, a, b) {
        ov.seg([a.x, a.y], [b.x, b.y], LINE_PX, col);
    }
}

/// A band's corners in the frame's coordinates, clockwise from its top-left.
fn band_corners(r: Rect) -> [Point; 4] {
    [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(|(x, y)| Point::new(x, y))
}

/// Segment `a`–`b` cut to every area in `clip`.
fn cut_segment(clip: &[ClipArea], a: Point, b: Point) -> Vec<(Point, Point)> {
    let mut parts = vec![(a, b)];
    for area in clip {
        parts = parts
            .into_iter()
            .flat_map(|(a, b)| area.segment(a, b))
            .collect();
    }
    parts
}

/// Convex polygon `poly` cut to every area in `clip`, each part convex.
fn cut_polygon(clip: &[ClipArea], poly: &[Point]) -> Vec<Vec<Point>> {
    let mut parts = vec![poly.to_vec()];
    for area in clip {
        parts = parts.iter().flat_map(|p| area.polygon(p)).collect();
    }
    parts
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A 100 × 100 circle, as the rounded square whose corners are half its side.
    fn circle() -> BezPath {
        figcraft_geom::rounded_rect(100.0, 100.0, [50.0; 4], 0.0)
    }

    #[test]
    fn rows_cut_by_a_circle_split_into_parts_that_each_fill_and_together_cover_it() {
        let clip = ClipArea::of(&circle(), 0.25);
        let mut total = 0.0;
        // Two equal rows meeting across the middle, where the outline has a vertex.
        for (y0, y1) in [(0.0, 50.0), (50.0, 100.0)] {
            let band = [
                Point::new(0.0, y0),
                Point::new(100.0, y0),
                Point::new(100.0, y1),
                Point::new(0.0, y1),
            ];
            for p in clip.polygon(&band) {
                let a = area(&p);
                assert!(a > 1e-6, "rows {y0}–{y1}: a part with no area, {p:?}");
                assert!(
                    p.iter().all(|q| q.y >= y0 - 1e-9 && q.y <= y1 + 1e-9),
                    "rows {y0}–{y1}: a part outside the row, {p:?}"
                );
                total += a;
            }
        }
        let disc = std::f64::consts::PI * 50.0 * 50.0;
        assert!(
            (total - disc).abs() < disc * 0.01,
            "the parts cover the circle: {total} of {disc}"
        );
    }

    #[test]
    fn a_line_along_a_strip_boundary_comes_back_once() {
        // A circle's outline has a vertex at its middle height, where two strips meet.
        let clip = ClipArea::of(&circle(), 0.25);
        let parts = clip.segment(Point::new(-10.0, 50.0), Point::new(110.0, 50.0));
        assert_eq!(parts.len(), 1, "one line, not one per strip: {parts:?}");
        let length = (parts[0].1 - parts[0].0).hypot();
        assert!((length - 100.0).abs() < 0.5, "across the circle: {length}");
    }

    #[test]
    fn a_small_piece_far_from_the_origin_keeps_its_area() {
        let at = |x: f32, y: f32| point(10_000.0 + x, 10_000.0 + y);
        let square = [at(0.0, 0.0), at(0.1, 0.0), at(0.1, 0.1), at(0.0, 0.1)];
        let a = screen_area(&square);
        assert!((a - 0.01).abs() < 0.001, "a tenth of a point square: {a}");
    }

    #[test]
    fn a_concave_outline_cuts_a_line_into_the_parts_inside_it() {
        // A U: a 30 × 30 square with a 10 × 20 notch cut from the middle of its top.
        let mut u = BezPath::new();
        u.move_to((0.0, 0.0));
        for p in [
            (10.0, 0.0),
            (10.0, 20.0),
            (20.0, 20.0),
            (20.0, 0.0),
            (30.0, 0.0),
            (30.0, 30.0),
            (0.0, 30.0),
        ] {
            u.line_to(p);
        }
        u.close_path();
        let clip = ClipArea::of(&u, 0.1);
        let across = clip.segment(Point::new(-5.0, 10.0), Point::new(35.0, 10.0));
        assert_eq!(across.len(), 2, "both arms, not the notch: {across:?}");
        assert!(across
            .iter()
            .all(|(a, b)| a.x.max(b.x) <= 10.0 + 1e-9 || a.x.min(b.x) >= 20.0 - 1e-9));
        let length: f64 = across.iter().map(|(a, b)| (*b - *a).hypot()).sum();
        assert!((length - 20.0).abs() < 1e-9, "the arms' width: {length}");
        // A band over the notch keeps the two arms' parts.
        let band = [
            Point::new(5.0, 5.0),
            Point::new(25.0, 5.0),
            Point::new(25.0, 15.0),
            Point::new(5.0, 15.0),
        ];
        let parts = clip.polygon(&band);
        // Shoelace areas of the parts.
        let area_of = |p: &Vec<Point>| {
            (0..p.len())
                .map(|i| p[i].to_vec2().cross(p[(i + 1) % p.len()].to_vec2()))
                .sum::<f64>()
                .abs()
                / 2.0
        };
        let covered: f64 = parts.iter().map(area_of).sum();
        assert!(
            (covered - 100.0).abs() < 1e-6,
            "two 5 × 10 parts: {covered}"
        );
    }

    #[test]
    fn the_tolerance_is_a_quarter_of_a_screen_point() {
        assert!((tolerance(1.0) - 0.25).abs() < 1e-12);
        assert!((tolerance(4.0) - 0.0625).abs() < 1e-12);
        assert_eq!(tolerance(1e12), 1e-6, "a floor keeps the flattening finite");
        for bad in [0.0, -2.0, f64::NAN, f64::INFINITY] {
            assert_eq!(tolerance(bad), 0.25, "a zoom of {bad} is no zoom");
        }
    }

    #[test]
    fn a_piece_with_no_area_fills_nothing() {
        let square = |x: f32| {
            vec![
                point(x, 0.0),
                point(x + 10.0, 0.0),
                point(x + 10.0, 10.0),
                point(x, 10.0),
            ]
        };
        assert!(band_path(&[square(0.0)]).is_some(), "a real square fills");
        let sliver = vec![
            point(0.0, 0.0),
            point(10.0, 0.0),
            point(10.0, 0.0),
            point(0.0, 0.0),
        ];
        assert!(
            band_path(&[sliver]).is_none(),
            "a piece with no area fills nothing"
        );
        assert!(band_path(&[]).is_none(), "no pieces, no path");
    }
}
