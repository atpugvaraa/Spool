//! The measurement overlay: the distances a drag measures, drawn over the canvas.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/measure_overlay.rs`, which
//! is the specification: the dashed extension lines of a measurement, a cross
//! marker on a point snapped onto, the outline of the layer measured to, and
//! distance labels placed so they never overlap one another and stay the same
//! size at every zoom.
//!
//! # What this layer does
//!
//! It reads the engine's published overlay ([`Overlay`]) and draws:
//!
//! - the measured box's outline;
//! - each guide: a cross for a zero-length one (the marker on a snapped
//!   point), a dashed line for an extension line, a solid one otherwise;
//! - a pill label at each labelled line, in [`theme::SNAP_GUIDE`] with white
//!   ink, kept clear of the selection's size label and of one another.
//!
//! # It writes nothing
//!
//! This is a read-only surface: it measures and paints, and runs no command and
//! changes no document. There is no ownership question to answer, because it
//! owns no persisted property: the overlay is runtime state the engine
//! publishes each frame, and nothing here reaches `lamine.yaml` or the authored
//! source.
//!
//! # What is not here
//!
//! figcraft also draws the measurements kept on the canvas in Dev Mode. Spool
//! has no Dev Mode measured-lines cache, so there is nothing to pass as saved
//! lines yet; [`Measurements::of`] takes them as a parameter so the cache can be
//! added without touching the placement.
//!
//! The label to keep clear of (the selection's size pill) is `avoid`. The canvas
//! draws that pill inside `transform_box`, which returns nothing today, so the
//! canvas has no pill bounds to hand over yet: it passes `None` until
//! `transform_box` returns them.
use std::cell::RefCell;
use std::rc::Rc;

use figcraft_engine::snap::Guide;
use figcraft_engine::tools::Overlay;
use figcraft_engine::{Session, ViewState};
use figcraft_geom::Point;
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, Edges, FontWeight, Hsla,
    InteractiveElement, IntoElement, PaintQuad, ParentElement, PathBuilder, Pixels,
    Point as GPoint, ShapedLine, SharedString, Size, Styled, TextAlign, TextRun, Window,
};

use super::{page_to_screen, px_point, Viewport};
use crate::theme;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Space between a label and the line it labels (or another label), in logical
/// pixels.
const GAP: f32 = 4.0;

/// Padding inside a label's pill.
const PAD: GPoint<f32> = point(4.0, 2.0);

/// The size of a label's text, in points.
const LABEL_PT: f32 = 10.0;

/// A label's line box, as a multiple of the point size.
const LABEL_LINE: f32 = 1.2;

/// The corner radius of a label's pill.
const PILL_RADIUS: f32 = 3.0;

/// The half-length of a zero-length guide's cross marker.
const MARKER_ARM: f32 = 4.0;

/// The width of a marker's stroke.
const MARKER_PX: f32 = 1.5;

/// A dashed extension line's dash, and the gap after it.
const DASH: f32 = 3.0;
const DASH_GAP: f32 = 2.0;

/// The width of a measurement line.
const LINE_PX: f32 = 1.0;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// One line of the measurement overlay, in page coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct MeasureLine {
    /// The line's start.
    pub a: Point,
    /// The line's end.
    pub b: Point,
    /// The distance shown at its middle, if any.
    pub label: Option<String>,
    /// Whether it is a measurement's extension line, drawn dashed.
    pub dashed: bool,
}

impl MeasureLine {
    /// Whether the line is a single point: drawn as a cross marker.
    pub fn is_marker(&self) -> bool {
        self.a == self.b
    }
}

/// What the overlay measures this frame: the box outlined, and the lines with
/// their labels.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Measurements {
    /// The box of the layer or frame measured to (x0, y0, x1, y1), in page units.
    pub box_outline: Option<[f64; 4]>,
    /// The measurement lines, in page units.
    pub lines: Vec<MeasureLine>,
}

impl Measurements {
    /// The measurements in `overlay`, followed by `saved` lines kept on the canvas.
    pub fn of(overlay: &Overlay, saved: &[Guide]) -> Self {
        Self {
            box_outline: overlay.measure_box,
            lines: overlay
                .guides
                .iter()
                .chain(saved)
                .map(|g| MeasureLine {
                    a: Point::new(g.x0, g.y0),
                    b: Point::new(g.x1, g.y1),
                    label: g.label.clone(),
                    dashed: g.dashed,
                })
                .collect(),
        }
    }

    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.box_outline.is_none() && self.lines.is_empty()
    }
}

// ---------------------------------------------------------------------------
// Placing the labels
// ---------------------------------------------------------------------------

/// Label boxes for lines `(a, b, label size)` in screen space: centred on the
/// line when it is long enough to show around the label, else (or when that
/// spot is taken) slid along it, then beside it (below a horizontal line, right
/// of a vertical one, then the other side, further out each time) until it
/// clears `avoid` and every label placed before it.
pub fn place_labels(
    lines: &[(GPoint<f32>, GPoint<f32>, Size<Pixels>)],
    avoid: &[Bounds<Pixels>],
) -> Vec<Bounds<Pixels>> {
    let mut placed: Vec<Bounds<Pixels>> = avoid.to_vec();
    for (a, b, size) in lines {
        let mid = point((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        let d = *b - *a;
        let horizontal = d.x.abs() >= d.y.abs();
        // Along the line and out from it: the unit direction and one label's step.
        let (dir, out) = if horizontal {
            (point(1.0, 0.0), point(0.0, 1.0))
        } else {
            (point(0.0, 1.0), point(1.0, 0.0))
        };
        let (along, across) = if horizontal {
            (f32::from(size.width), f32::from(size.height))
        } else {
            (f32::from(size.height), f32::from(size.width))
        };
        let length = (d.x * d.x + d.y * d.y).sqrt();
        let room = (length - along) / 2.0 - GAP;
        let mut centres: Vec<GPoint<f32>> = Vec::new();
        if room >= 0.0 {
            centres.push(mid);
            // Slid along the line, both ways, while it still lies on the line.
            let mut n = 1.0;
            while n * (along + GAP) <= room && centres.len() < 32 {
                let step = n * (along + GAP);
                centres.extend([
                    point(mid.x + dir.x * step, mid.y + dir.y * step),
                    point(mid.x - dir.x * step, mid.y - dir.y * step),
                ]);
                n += 1.0;
            }
        }
        for n in 0..32 {
            let off = across / 2.0 + GAP + n as f32 * (across + GAP);
            centres.extend([
                point(mid.x + out.x * off, mid.y + out.y * off),
                point(mid.x - out.x * off, mid.y - out.y * off),
            ]);
        }
        let free =
            |r: &Bounds<Pixels>| !placed.iter().any(|p| p.dilate(px(GAP / 2.0)).intersects(r));
        // Past every candidate (dozens of labels on one spot): stack below
        // everything placed.
        let r = centres
            .into_iter()
            .map(|c| Bounds::centered_at(point(px(c.x), px(c.y)), *size))
            .find(free)
            .unwrap_or_else(|| {
                let bottom = placed
                    .iter()
                    .map(|p| p.bottom_right().y)
                    .fold(px(mid.y), |low, y| low.max(y));
                Bounds::new(point(px(mid.x) - size.width * 0.5, bottom + px(GAP)), *size)
            });
        placed.push(r);
    }
    placed.split_off(avoid.len())
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// The measurement overlay's colour: the canvas's snap-guide magenta.
fn guide_colour() -> Hsla {
    Hsla::from(rgb(theme::SNAP_GUIDE))
}

/// The ink of a label: white, read on the pill's own colour.
fn white() -> Hsla {
    Hsla::from(rgb(0xffffff))
}

/// The measurement overlay's painter: page coordinates in, GPUI primitives out.
struct MeasurePainter<'a> {
    window: &'a mut Window,
    app: &'a mut App,
    view: ViewState,
    viewport: Viewport,
}

impl MeasurePainter<'_> {
    /// A page point on screen.
    fn at(&self, p: Point) -> GPoint<f32> {
        page_to_screen(&self.view, self.viewport, p.x, p.y)
    }

    /// A line through two window points.
    fn line(&mut self, a: GPoint<f32>, b: GPoint<f32>, width: f32, colour: Hsla) {
        let mut path = PathBuilder::stroke(px(width));
        path.move_to(px_point(a));
        path.line_to(px_point(b));
        if let Ok(p) = path.build() {
            self.window.paint_path(p, colour);
        }
    }

    /// A line in dashes: `DASH` drawn, `DASH_GAP` skipped, along `a`-`b`.
    fn dashed(&mut self, a: GPoint<f32>, b: GPoint<f32>, width: f32, colour: Hsla) {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let length = (dx * dx + dy * dy).sqrt();
        if length <= f32::EPSILON {
            return;
        }
        let (ux, uy) = (dx / length, dy / length);
        let mut start = 0.0;
        while start < length {
            let end = (start + DASH).min(length);
            self.line(
                point(a.x + ux * start, a.y + uy * start),
                point(a.x + ux * end, a.y + uy * end),
                width,
                colour,
            );
            start += DASH + DASH_GAP;
        }
    }

    /// The cross marker of a zero-length guide: two diagonal arms through `at`.
    fn cross(&mut self, at: GPoint<f32>, colour: Hsla) {
        for d in [
            point(MARKER_ARM, MARKER_ARM),
            point(MARKER_ARM, -MARKER_ARM),
        ] {
            self.line(at - d, at + d, MARKER_PX, colour);
        }
    }

    /// A rounded rectangle in `fill`.
    fn fill_radii(&mut self, bounds: Bounds<Pixels>, radius: f32, fill: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: Corners::all(px(radius)),
            background: fill.into(),
            border_widths: Default::default(),
            border_color: white().alpha(0.0),
            border_style: Default::default(),
        });
    }

    /// A rectangular outline `width` thick.
    fn outline(&mut self, bounds: Bounds<Pixels>, width: f32, colour: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: Corners::all(px(0.0)),
            background: colour.alpha(0.0).into(),
            border_widths: Edges::all(px(width)),
            border_color: colour,
            border_style: Default::default(),
        });
    }

    /// A label's text, laid out at the label size in semibold.
    fn shape(&self, text: &str) -> ShapedLine {
        let mut font = self.window.text_style().font();
        font.weight = FontWeight::SEMIBOLD;
        let run = TextRun {
            len: text.len(),
            font,
            color: white(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        self.window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            px(LABEL_PT),
            &[run],
            None,
        )
    }

    /// Draw the measured box, the lines, and the labels placed clear of `avoid`
    /// and of one another.
    fn draw(&mut self, m: &Measurements, avoid: Option<Bounds<Pixels>>) {
        let colour = guide_colour();
        if let Some([x0, y0, x1, y1]) = m.box_outline {
            let a = self.at(Point::new(x0, y0));
            let b = self.at(Point::new(x1, y1));
            let (left, right) = (a.x.min(b.x), a.x.max(b.x));
            let (top, bottom) = (a.y.min(b.y), a.y.max(b.y));
            self.outline(
                Bounds::new(
                    point(px(left), px(top)),
                    size(px(right - left), px(bottom - top)),
                ),
                LINE_PX,
                colour,
            );
        }
        let mut labels: Vec<(GPoint<f32>, GPoint<f32>, String)> = Vec::new();
        for l in &m.lines {
            let a = self.at(l.a);
            let b = self.at(l.b);
            if l.is_marker() {
                self.cross(a, colour);
            } else if l.dashed {
                self.dashed(a, b, LINE_PX, colour);
            } else {
                self.line(a, b, LINE_PX, colour);
            }
            if let Some(label) = &l.label {
                labels.push((a, b, label.clone()));
            }
        }
        // The pills: shaped, sized, placed, then drawn.
        let galleys: Vec<ShapedLine> = labels.iter().map(|(_, _, l)| self.shape(l)).collect();
        let sizes: Vec<(GPoint<f32>, GPoint<f32>, Size<Pixels>)> = labels
            .iter()
            .zip(&galleys)
            .map(|((a, b, _), g)| {
                (
                    *a,
                    *b,
                    size(
                        px(f32::from(g.width()) + PAD.x * 2.0),
                        px(LABEL_PT * LABEL_LINE + PAD.y * 2.0),
                    ),
                )
            })
            .collect();
        let avoid: Vec<Bounds<Pixels>> = avoid.into_iter().collect();
        for (r, g) in place_labels(&sizes, &avoid).into_iter().zip(galleys) {
            self.fill_radii(r, PILL_RADIUS, colour);
            let _ = g.paint(
                r.origin + point(px(PAD.x), px(PAD.y)),
                px(LABEL_PT * LABEL_LINE),
                TextAlign::Left,
                None,
                self.window,
                self.app,
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What the measure layer remembers between frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeasureState {
    /// Where the canvas is: the layer's own bounds.
    pub viewport: Viewport,
    /// The selection's size label, which the measurement labels keep clear of.
    pub avoid: Option<Bounds<Pixels>>,
}

impl Default for MeasureState {
    fn default() -> Self {
        Self {
            viewport: Viewport::empty(),
            avoid: None,
        }
    }
}

/// What the layer reads from the session in one go.
struct Read {
    /// The camera.
    view: ViewState,
    /// What the canvas should draw on top of the scene.
    overlay: Overlay,
}

/// The session's state, read once.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        view: ds.view.clone(),
        overlay: session.tool.overlay.clone(),
    })
}

/// The measurement overlay's layer: the measured box, the lines, and their
/// labels over the canvas.
///
/// A plain element rather than an entity, and that is the whole design: it is
/// mounted over the canvas, and it must be drawn again whenever the canvas is
/// (a pan moves every measurement on it) so it must not be cached the way an
/// entity's element is. The state it remembers between frames therefore lives
/// in a cell the canvas owns.
pub struct MeasureLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// Where the canvas is, and the label to keep clear of.
    state: Rc<RefCell<MeasureState>>,
}

impl MeasureLayer {
    /// A layer over the canvas, keeping the labels clear of `avoid`.
    pub fn new(session: Rc<RefCell<Session>>, avoid: Option<Bounds<Pixels>>) -> Self {
        Self::with_state(
            session,
            Rc::new(RefCell::new(MeasureState {
                viewport: Viewport::empty(),
                avoid,
            })),
        )
    }

    /// A layer over the canvas with a state the canvas already owns, so the
    /// `avoid` label can be updated between frames.
    pub fn with_state(session: Rc<RefCell<Session>>, state: Rc<RefCell<MeasureState>>) -> Self {
        Self { session, state }
    }

    /// The layer's state, for a canvas that owns it.
    pub fn state(&self) -> Rc<RefCell<MeasureState>> {
        Rc::clone(&self.state)
    }

    /// The layer's element: the measurements, drawn over the canvas.
    pub fn element(self) -> impl IntoElement {
        let prepaint_state = Rc::clone(&self.state);
        let paint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        div()
            .id("measure-layer")
            .debug_selector(|| "measure-layer".to_string())
            .absolute()
            .size_full()
            .child(
                canvas(
                    move |bounds, _window, _app| {
                        prepaint_state.borrow_mut().viewport = Viewport::new(bounds);
                        bounds
                    },
                    move |_bounds, _prepainted, window, app| {
                        paint(&paint_session, &paint_state, window, app);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// Draw the measurement overlay: the measured box, its lines, and their labels.
fn paint(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<MeasureState>>,
    window: &mut Window,
    app: &mut App,
) {
    let Some(r) = read(session) else { return };
    let measurements = Measurements::of(&r.overlay, &[]);
    if measurements.is_empty() {
        return;
    }
    let (viewport, avoid) = {
        let state = state.borrow();
        (state.viewport, state.avoid)
    };
    let mut painter = MeasurePainter {
        window,
        app,
        view: r.view,
        viewport,
    };
    painter.draw(&measurements, avoid);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::Document;
    use gpui::{Context, Render, TestAppContext, VisualTestContext};

    /// A label's size in the placement tests: the reference's 24x14.
    fn label_size() -> Size<Pixels> {
        size(px(24.0), px(14.0))
    }

    /// Whether no two boxes overlap.
    fn no_overlaps(r: &[Bounds<Pixels>]) -> bool {
        r.iter()
            .enumerate()
            .all(|(i, a)| r.iter().skip(i + 1).all(|b| !a.intersects(b)))
    }

    /// A guide line, as the overlay publishes it.
    fn guide(x0: f64, y0: f64, x1: f64, y1: f64, label: Option<&str>, dashed: bool) -> Guide {
        Guide {
            x0,
            y0,
            x1,
            y1,
            label: label.map(str::to_owned),
            dashed,
        }
    }

    // --- placing the labels -------------------------------------------------

    #[test]
    fn long_lines_carry_their_label_in_the_middle() {
        let r = place_labels(
            &[
                (point(0.0, 50.0), point(200.0, 50.0), label_size()),
                (point(50.0, 0.0), point(50.0, 300.0), label_size()),
            ],
            &[],
        );
        assert_eq!(r[0].center(), point(px(100.0), px(50.0)));
        assert_eq!(r[1].center(), point(px(50.0), px(150.0)));
    }

    #[test]
    fn short_lines_put_the_label_beside_them() {
        let r = place_labels(
            &[
                (point(0.0, 50.0), point(10.0, 50.0), label_size()),
                (point(50.0, 0.0), point(50.0, 6.0), label_size()),
            ],
            &[],
        );
        assert!(
            r[0].origin.y > px(50.0),
            "below a short horizontal line: {:?}",
            r[0]
        );
        assert!(
            r[1].origin.x > px(50.0),
            "right of a short vertical line: {:?}",
            r[1]
        );
    }

    #[test]
    fn labels_never_overlap_even_when_crowded() {
        // Zoomed far out: every line collapses onto one spot.
        let crowd: Vec<(GPoint<f32>, GPoint<f32>, Size<Pixels>)> = (0..100)
            .map(|i| {
                (
                    point(10.0, 10.0),
                    point(10.0 + (i % 2) as f32 * 0.5, 10.0 + (i % 3) as f32 * 0.5),
                    label_size(),
                )
            })
            .collect();
        assert!(no_overlaps(&place_labels(&crowd, &[])));
        // Parallel lines a few pixels apart.
        let close: Vec<(GPoint<f32>, GPoint<f32>, Size<Pixels>)> = (0..6)
            .map(|i| {
                (
                    point(0.0, i as f32 * 3.0),
                    point(100.0, i as f32 * 3.0),
                    label_size(),
                )
            })
            .collect();
        let r = place_labels(&close, &[]);
        assert!(no_overlaps(&r));
        assert_eq!(
            r[0].center(),
            point(px(50.0), px(0.0)),
            "the first keeps its place"
        );
    }

    #[test]
    fn labels_keep_clear_of_the_size_label() {
        let size_label = Bounds::centered_at(point(px(50.0), px(100.0)), size(px(60.0), px(16.0)));
        // A long line slides its label along itself, past the size label.
        let r = place_labels(
            &[(point(50.0, 80.0), point(50.0, 200.0), label_size())],
            &[size_label],
        );
        assert_eq!(r.len(), 1);
        assert!(
            !r[0].intersects(&size_label) && r[0].center().x == px(50.0),
            "{:?}",
            r[0]
        );
        // A short one moves beside it.
        let r = place_labels(
            &[(point(50.0, 90.0), point(50.0, 110.0), label_size())],
            &[size_label],
        );
        assert!(!r[0].intersects(&size_label), "{:?}", r[0]);
    }

    #[test]
    fn a_line_just_long_enough_keeps_its_label_centred() {
        // The label (24 wide) plus a gap each side: exactly 32.
        let r = place_labels(&[(point(0.0, 0.0), point(32.0, 0.0), label_size())], &[]);
        assert_eq!(r[0].center(), point(px(16.0), px(0.0)));
        // One pixel shorter: no room left on the line, so beside it.
        let r = place_labels(&[(point(0.0, 0.0), point(31.0, 0.0), label_size())], &[]);
        assert!(
            r[0].origin.y > px(0.0),
            "a shorter line moves the label beside it: {:?}",
            r[0]
        );
    }

    // --- the model ----------------------------------------------------------

    #[test]
    fn the_overlay_and_the_saved_lines_are_measured() {
        let overlay = Overlay {
            measure_box: Some([0.0, 0.0, 100.0, 50.0]),
            guides: vec![
                guide(0.0, 10.0, 100.0, 10.0, Some("100"), true),
                guide(20.0, 20.0, 20.0, 20.0, None, false),
            ],
            ..Overlay::default()
        };
        let saved = [guide(5.0, 0.0, 5.0, 50.0, Some("50"), false)];
        let m = Measurements::of(&overlay, &saved);
        assert_eq!(
            m.box_outline,
            Some([0.0, 0.0, 100.0, 50.0]),
            "the measured box is kept"
        );
        assert_eq!(m.lines.len(), 3, "two overlay lines and one saved");
        assert_eq!(m.lines[0].label.as_deref(), Some("100"));
        assert!(m.lines[0].dashed, "an extension line stays dashed");
        assert!(m.lines[1].is_marker(), "a zero-length line is a marker");
        assert_eq!(
            m.lines[2].a,
            Point::new(5.0, 0.0),
            "the saved line follows the overlay's"
        );
    }

    #[test]
    fn nothing_on_the_overlay_is_nothing_to_measure() {
        let m = Measurements::of(&Overlay::default(), &[]);
        assert!(m.is_empty());
        assert!(place_labels(&[], &[]).is_empty(), "no lines, no labels");
    }

    // --- the layer ----------------------------------------------------------

    /// A session with one page and nothing on it.
    fn session() -> Rc<RefCell<Session>> {
        Rc::new(RefCell::new(Session::with_document(Document::new(
            "Project",
        ))))
    }

    #[test]
    fn a_new_layer_keeps_the_avoid_box_and_starts_unlaid_out() {
        let avoid = Some(Bounds::centered_at(
            point(px(10.0), px(20.0)),
            size(px(30.0), px(10.0)),
        ));
        let layer = MeasureLayer::new(session(), avoid);
        let state = layer.state();
        let state = state.borrow();
        assert_eq!(state.avoid, avoid, "the label to keep clear of");
        assert_eq!(state.viewport, Viewport::empty(), "nothing is laid out yet");
    }

    /// The window the layer is drawn in.
    const WINDOW: (f32, f32) = (1200.0, 900.0);

    /// The measure layer on its own, in a window.
    struct LayerView {
        session: Rc<RefCell<Session>>,
        avoid: Option<Bounds<Pixels>>,
    }

    impl Render for LayerView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            // A size of its own, so the layer's bounds are the ones the test
            // says they are.
            div()
                .w(px(WINDOW.0))
                .h(px(WINDOW.1))
                .child(MeasureLayer::new(self.session.clone(), self.avoid).element())
        }
    }

    /// The layer, drawn in a window of its own.
    fn open_layer(
        cx: &mut TestAppContext,
        session: Rc<RefCell<Session>>,
        avoid: Option<Bounds<Pixels>>,
    ) -> &mut VisualTestContext {
        let (view, window) =
            crate::engine::ui::test_window(cx, move |_, _cx| LayerView { session, avoid });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(WINDOW.0), px(WINDOW.1)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        window
    }

    #[gpui::test]
    fn the_layer_is_drawn_in_the_window(cx: &mut TestAppContext) {
        let session = session();
        {
            let mut session = session.borrow_mut();
            session.tool.overlay.measure_box = Some([10.0, 10.0, 100.0, 80.0]);
            session
                .tool
                .overlay
                .guides
                .push(guide(0.0, 10.0, 100.0, 10.0, Some("100"), true));
            session
                .tool
                .overlay
                .guides
                .push(guide(50.0, 50.0, 50.0, 50.0, None, false));
            session
                .tool
                .overlay
                .guides
                .push(guide(0.0, 0.0, 0.0, 100.0, Some("100"), false));
        }
        let avoid = Bounds::centered_at(point(px(600.0), px(450.0)), size(px(60.0), px(16.0)));
        let window = open_layer(cx, session, Some(avoid));
        let bounds = window
            .debug_bounds("measure-layer")
            .expect("the measure layer is laid out");
        assert_eq!(
            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            WINDOW,
            "the layer fills the window it is drawn in"
        );
    }
}
