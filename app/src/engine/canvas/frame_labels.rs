//! Frame labels and stats: a top-level frame's name and its layer count.
//!
//! Ported from figcraft's `ui-egui/src/canvas/frame_labels.rs` and
//! `canvas/frame_stats.rs`, which are the specification.
//!
//! # What a frame label is
//!
//! A frame's name sits just above its top edge, a section's name is a pill
//! inside its top-left corner, and on a rotated frame the label is placed along
//! the top edge as seen: [`label_edge`] returns the corner to start at, the
//! angle the edge reads along, and the edge's length, so the label is cut to
//! the edge. A mirrored frame reads left to right as far as its rotation
//! allows, and the label always sits on the side away from the frame.
//!
//! Each label's area is published to the engine (`Session::tool.labels`), so
//! pressing a label selects and drags its frame like pressing the frame itself.
//!
//! # The GPUI limit
//!
//! GPUI at this revision cannot turn a text run: there is no rotated text in
//! the text system. A rotated frame's label is therefore placed at the turned
//! edge's corner (the placement is the reference's) but drawn axis-aligned, and
//! the area published for hit testing is the axis-aligned area that was drawn,
//! not the reference's turned quad. Hit testing matches what the reader sees.
//!
//! # Frame statistics
//!
//! [`FrameStats`] keeps the reference's model: frames drawn, repaint requests
//! by call site, and the frames timed with their mean and longest build. GPUI
//! has no repaint-cause feed like egui's, so [`FrameStats::record`] takes the
//! call sites as an argument rather than reading them from a context; the
//! `times`/`causes` JSON keeps the reference's wording exactly.
//!
//! # What is not here
//!
//! The reference's rename field (`rename_field`, `commit_released_rename`) is
//! UI state over the label: Spool has no label rename flow yet, so there is
//! nothing to port it onto.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::{Document, Node, NodeId, NodeKind};
use figcraft_engine::{Session, ViewState};
use figcraft_geom::Point;
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, FontWeight, Hsla, InteractiveElement,
    IntoElement, PaintQuad, ParentElement, PathBuilder, Pixels, Point as GPoint, ShapedLine,
    SharedString, Styled, TextAlign, TextRun, Window,
};
use serde_json::{json, Value};

use super::{boards, node_quad, page_to_screen, screen_to_page, Palette, Viewport};
use crate::engine::panel_devmode;
use crate::theme;

/// The size a frame label is drawn at, in points.
const LABEL_PT: f32 = 11.0;

/// A label's line box, as a multiple of the point size.
const LABEL_LINE: f32 = 1.2;

/// The gap between a label's text and its edge, or between it and the frame's
/// top edge, in logical pixels.
const LABEL_GAP: f32 = 16.0;

/// The room a section pill's padding takes, and its eye glyph when its
/// contents are hidden.
const PILL_PAD: f32 = 16.0;
const EYE_W: f32 = 16.0;

/// The widest a label is allowed to grow, whatever the frame's edge.
const MAX_LABEL_W: f32 = 480.0;

/// The narrowest a label is allowed to be, so a tiny frame still gets a
/// readable ellipsis.
const MIN_LABEL_W: f32 = 20.0;

/// A section's pill corner radius.
const PILL_RADIUS: f32 = 4.0;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// Where a label goes on screen: the corner it starts at, the angle it reads
/// along (radians, clockwise on screen) and the length of the frame's edge
/// along that direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelEdge {
    /// The screen point the label starts at.
    pub corner: GPoint<f32>,
    /// The direction the label reads along, clockwise from the screen's x axis.
    pub angle: f32,
    /// The length of the frame's edge along that direction.
    pub len: f32,
}

/// The label edge of a frame whose local corners `(0, 0)`, `(w, 0)` and
/// `(0, h)` show at `p00`, `p10` and `p01`: its top edge as seen, read along the
/// frame's rotation.
///
/// A mirrored frame reads left to right as far as its rotation allows (a
/// flipped frame's label isn't upside down), and the label always sits on the
/// side away from the frame.
pub fn label_edge(p00: GPoint<f32>, p10: GPoint<f32>, p01: GPoint<f32>) -> LabelEdge {
    let ex = point(p10.x - p00.x, p10.y - p00.y);
    let ey = point(p01.x - p00.x, p01.y - p00.y);
    let len = (ex.x * ex.x + ex.y * ex.y).sqrt();
    if !len.is_finite() || len <= 1e-3 {
        return LabelEdge {
            corner: p00,
            angle: 0.0,
            len: 0.0,
        };
    }
    let mirrored = ex.x * ey.y - ex.y * ey.x < 0.0;
    // Read along local -x (starting at x = w) when that is the upright way for
    // a mirrored frame.
    let reversed = mirrored && ex.x < 0.0;
    let d = if reversed { point(-ex.x, -ex.y) } else { ex };
    // "Up" for the text; the label goes on the edge whose outside that is.
    let up = point(d.y, -d.x);
    let bottom = up.x * ey.x + up.y * ey.y > 0.0;
    let corner = point(
        p00.x + if reversed { ex.x } else { 0.0 } + if bottom { ey.x } else { 0.0 },
        p00.y + if reversed { ex.y } else { 0.0 } + if bottom { ey.y } else { 0.0 },
    );
    LabelEdge {
        corner,
        angle: d.y.atan2(d.x),
        len,
    }
}

/// The text of a node's label: its name, or its kind's name when it has none.
pub fn label_text(n: &Node) -> &str {
    if n.name.is_empty() {
        n.kind.label()
    } else {
        &n.name
    }
}

/// `text` cut to `max_width` with an ellipsis, keeping its start, `width`
/// measuring a candidate.
///
/// Keeping the logical start is what a right-to-left name wants too: its start
/// is on the right, so the ellipsis lands at the visual end (the left) once the
/// text is shaped.
pub fn elide(text: &str, max_width: f32, mut width: impl FnMut(&str) -> f32) -> String {
    if width(text) <= max_width {
        return text.to_owned();
    }
    const ELLIPSIS: &str = "…";
    let mut end = text.len();
    while let Some((i, _)) = text[..end].char_indices().next_back() {
        end = i;
        let candidate = format!("{}{ELLIPSIS}", &text[..end]);
        if width(&candidate) <= max_width {
            return candidate;
        }
    }
    ELLIPSIS.to_owned()
}

/// Why a label is drawn in its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emphasis {
    /// An ordinary frame.
    Normal,
    /// The pointer is over it.
    Hovered,
    /// It is selected.
    Selected,
    /// It is a component or a component set, drawn in the component colour.
    Component,
}

impl Emphasis {
    /// The emphasis of `n`, given whether it is selected or hovered.
    pub fn of(n: &Node, selected: bool, hovered: bool) -> Self {
        if matches!(
            n.kind,
            NodeKind::Component { .. } | NodeKind::ComponentSet { .. }
        ) {
            Self::Component
        } else if selected {
            Self::Selected
        } else if hovered {
            Self::Hovered
        } else {
            Self::Normal
        }
    }

    /// The label's colour: a component's own colour, the accent when selected
    /// or hovered, else secondary text.
    pub fn colour(self, pal: &Palette) -> Hsla {
        match self {
            Self::Component => pal.component,
            Self::Selected | Self::Hovered => pal.accent,
            Self::Normal => pal.ink_soft,
        }
    }

    /// A section title's pill fill.
    pub fn fill(self, pal: &Palette) -> Hsla {
        match self {
            Self::Selected => pal.accent,
            _ => Hsla::from(rgb(theme::tokens_now().hover)),
        }
    }

    /// A section title's ink.
    pub fn ink(self, pal: &Palette) -> Hsla {
        if self == Self::Selected {
            pal.white
        } else {
            pal.ink
        }
    }
}

// ---------------------------------------------------------------------------
// Frame statistics
// ---------------------------------------------------------------------------

/// How many of the most frequent repaint causes [`FrameStats::causes`] lists.
const TOP_CAUSES: usize = 12;

/// Frame statistics for spotting wasted redraws: how many frames were drawn,
/// what asked for them (the `file:line` of each repaint request) and how long
/// building them took, read as [`FrameStats::times`] and [`FrameStats::causes`]
/// and reset with [`FrameStats::reset`]. An idle window should draw no frames
/// at all.
#[derive(Default, Debug, PartialEq)]
pub struct FrameStats {
    /// Frames drawn since the app started (or the last reset).
    pub frames: u64,
    /// Repaint requests by call site, counted once per frame they asked for.
    causes: BTreeMap<(&'static str, u32), u64>,
    /// The frames timed ([`Self::timed`]), their milliseconds together and the
    /// longest.
    timed: u64,
    total_ms: f64,
    max_ms: f64,
}

impl FrameStats {
    /// Count this frame and what asked for it (call once a frame).
    ///
    /// GPUI has no repaint-cause feed, so the caller passes the call sites it
    /// knows asked for this frame; an empty slice is a frame with no known
    /// cause.
    pub fn record(&mut self, causes: &[(&'static str, u32)]) {
        self.frames += 1;
        for c in causes {
            *self.causes.entry(*c).or_default() += 1;
        }
    }

    /// A frame took `ms` to build (the UI pass, before it is painted).
    pub fn timed(&mut self, ms: f64) {
        self.timed += 1;
        self.total_ms += ms;
        self.max_ms = self.max_ms.max(ms);
    }

    /// The frames timed since the last reset: `{frames, meanMs, maxMs}`.
    pub fn times(&self) -> Value {
        let mean = if self.timed == 0 {
            0.0
        } else {
            self.total_ms / self.timed as f64
        };
        json!({"frames": self.timed, "meanMs": mean, "maxMs": self.max_ms})
    }

    /// Forget everything counted so far.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The most frequent repaint causes, most frequent first:
    /// `[{at: "file:line", count}]`.
    pub fn causes(&self) -> Value {
        let mut top: Vec<(&(&'static str, u32), &u64)> = self.causes.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1));
        top.into_iter()
            .take(TOP_CAUSES)
            .map(|((file, line), n)| json!({"at": format!("{file}:{line}"), "count": n}))
            .collect()
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// A white ink: a label reads on the pill's own colour.
fn white() -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: 1.0,
        a: 1.0,
    }
}

/// Whether a section is big enough on screen to say in its middle that its
/// contents are hidden.
fn shows_hidden_message(edge_len: f32, height: f32) -> bool {
    edge_len > 120.0 && height > 60.0
}

/// The frame labels' painter: page coordinates in, GPUI primitives out.
struct LabelPainter<'a> {
    window: &'a mut Window,
    app: &'a mut App,
    view: ViewState,
    viewport: Viewport,
    pal: Palette,
}

impl LabelPainter<'_> {
    /// A page point on screen.
    fn at(&self, x: f64, y: f64) -> GPoint<f32> {
        page_to_screen(&self.view, self.viewport, x, y)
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

    /// A line of text, laid out in one style.
    fn shape(&self, text: &str, weight: FontWeight, colour: Hsla) -> ShapedLine {
        let mut font = self.window.text_style().font();
        font.weight = weight;
        let run = TextRun {
            len: text.len(),
            font,
            color: colour,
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

    /// `text` cut to `max_width` with an ellipsis, then shaped.
    fn shape_elided(
        &self,
        text: &str,
        max_width: f32,
        weight: FontWeight,
        colour: Hsla,
    ) -> ShapedLine {
        let cut = elide(text, max_width, |candidate| {
            f32::from(self.shape(candidate, weight, colour).width())
        });
        self.shape(&cut, weight, colour)
    }

    /// Draw `text` centred on `center`.
    fn centered(&mut self, text: &str, center: GPoint<f32>, colour: Hsla) {
        let galley = self.shape(text, FontWeight::NORMAL, colour);
        let width = f32::from(galley.width());
        let height = LABEL_PT * LABEL_LINE;
        let at = point(center.x - width / 2.0, center.y - height / 2.0);
        let _ = galley.paint(
            point(px(at.x), px(at.y)),
            px(height),
            TextAlign::Left,
            None,
            self.window,
            self.app,
        );
    }

    /// A component's glyph: four diamonds, in `colour`, in a 12 × 12 box at
    /// `at`.
    fn component_icon(&mut self, at: GPoint<f32>, colour: Hsla) {
        let center = point(at.x + 6.0, at.y + 6.0);
        let mut path = PathBuilder::fill();
        for (dx, dy) in [(0.0, -3.6), (3.6, 0.0), (0.0, 3.6), (-3.6, 0.0)] {
            let (x, y) = (center.x + dx, center.y + dy);
            path.add_polygon(
                &[
                    point(px(x), px(y - 2.2)),
                    point(px(x + 2.2), px(y)),
                    point(px(x), px(y + 2.2)),
                    point(px(x - 2.2), px(y)),
                ],
                true,
            );
        }
        if let Ok(p) = path.build() {
            self.window.paint_path(p, colour);
        }
    }

    /// A crossed-out eye: a section hiding its contents says so in its pill.
    /// Drawn in a 12 × 12 box at `at`.
    fn eye_off(&mut self, at: GPoint<f32>, colour: Hsla) {
        let (cx, cy) = (at.x + 6.0, at.y + 6.0);
        let mut path = PathBuilder::stroke(px(1.1));
        let radii = point(px(6.0), px(3.5));
        path.move_to(point(px(cx - 6.0), px(cy)));
        path.arc_to(radii, px(0.0), false, true, point(px(cx + 6.0), px(cy)));
        path.arc_to(radii, px(0.0), false, true, point(px(cx - 6.0), px(cy)));
        path.move_to(point(px(at.x + 2.0), px(at.y + 10.0)));
        path.line_to(point(px(at.x + 10.0), px(at.y + 2.0)));
        if let Ok(p) = path.build() {
            self.window.paint_path(p, colour);
        }
    }

    /// A frame's name, just above its top-left corner, with a component's icon
    /// when it is one. Returns the area drawn.
    fn frame_label(&mut self, n: &Node, edge: LabelEdge, emphasis: Emphasis) -> Bounds<Pixels> {
        let colour = emphasis.colour(&self.pal);
        let tl = edge.corner;
        let mut x = tl.x;
        if matches!(
            n.kind,
            NodeKind::Component { .. } | NodeKind::ComponentSet { .. }
        ) {
            self.component_icon(point(x, tl.y - LABEL_GAP), colour);
            x += 14.0;
        }
        let max = (edge.len - (x - tl.x)).max(MIN_LABEL_W);
        let galley = self.shape_elided(label_text(n), max, FontWeight::NORMAL, colour);
        let width = f32::from(galley.width());
        let height = LABEL_PT * LABEL_LINE;
        let end = x + width;
        let _ = galley.paint(
            point(px(x), px(tl.y - LABEL_GAP)),
            px(height),
            TextAlign::Left,
            None,
            self.window,
            self.app,
        );
        panel_devmode::paint_dev_status_badge(
            self.window,
            self.app,
            n,
            point(end + 6.0, tl.y - 9.0),
        );
        Bounds::new(
            point(px(tl.x), px(tl.y - LABEL_GAP - 2.0)),
            size(px(end - tl.x), px(height.max(12.0) + 2.0)),
        )
    }

    /// A section's title: a pill inside its top-left corner, with an eye when
    /// its contents are hidden. Returns the area drawn.
    fn section_pill(&mut self, n: &Node, edge: LabelEdge, emphasis: Emphasis) -> Bounds<Pixels> {
        let hidden = n.hides_contents();
        let ink = emphasis.ink(&self.pal);
        let eye = if hidden { EYE_W } else { 0.0 };
        let max = (edge.len - PILL_PAD - eye).clamp(MIN_LABEL_W, MAX_LABEL_W);
        let galley = self.shape_elided(label_text(n), max, FontWeight::SEMIBOLD, ink);
        let width = f32::from(galley.width());
        let height = LABEL_PT * LABEL_LINE;
        let r = Bounds::new(
            point(px(edge.corner.x), px(edge.corner.y)),
            size(px(width + PILL_PAD + eye), px(height + 8.0)),
        );
        self.fill_radii(r, PILL_RADIUS, emphasis.fill(&self.pal));
        if hidden {
            self.eye_off(
                point(f32::from(r.origin.x) + 8.0, f32::from(r.center().y) - 6.0),
                ink,
            );
        }
        let _ = galley.paint(
            r.origin + point(px(8.0 + eye), px(4.0)),
            px(height),
            TextAlign::Left,
            None,
            self.window,
            self.app,
        );
        panel_devmode::paint_dev_status_badge(
            self.window,
            self.app,
            n,
            point(f32::from(r.right()) + 6.0, f32::from(r.center().y)),
        );
        r
    }

    /// Draw `id`'s label if it is a frame-like layer or a section, and return
    /// its area in page coordinates for the engine's hit test.
    fn draw(
        &mut self,
        doc: &Document,
        id: NodeId,
        selected: bool,
        hovered: bool,
    ) -> Option<(NodeId, [Point; 4])> {
        let n = doc.node(id)?;
        if !(n.kind.is_frame_like() || matches!(n.kind, NodeKind::Section { .. })) {
            return None;
        }
        let q = node_quad(doc, id)?;
        let p00 = self.at(q[0].x, q[0].y);
        let p10 = self.at(q[1].x, q[1].y);
        let p01 = self.at(q[3].x, q[3].y);
        let edge = label_edge(p00, p10, p01);
        let emphasis = Emphasis::of(n, selected, hovered);
        let area = if matches!(n.kind, NodeKind::Section { .. }) {
            self.section_pill(n, edge, emphasis)
        } else {
            self.frame_label(n, edge, emphasis)
        };
        if n.hides_contents() {
            let height = ((p01.x - p00.x).powi(2) + (p01.y - p00.y).powi(2)).sqrt();
            if shows_hidden_message(edge.len, height) {
                let center = self.at((q[0].x + q[2].x) / 2.0, (q[0].y + q[2].y) / 2.0);
                self.centered(
                    "Contents hidden",
                    center,
                    Hsla::from(rgb(theme::tokens_now().text_tertiary)),
                );
            }
        }
        // The area as page points. It is the axis-aligned area that was drawn:
        // GPUI cannot turn the text with the frame, so hit testing follows what
        // the reader sees rather than the reference's turned quad.
        let corner = |p: GPoint<Pixels>| {
            screen_to_page(
                &self.view,
                self.viewport,
                point(f32::from(p.x), f32::from(p.y)),
            )
        };
        Some((
            id,
            [
                corner(area.origin),
                corner(area.top_right()),
                corner(area.bottom_right()),
                corner(area.bottom_left()),
            ],
        ))
    }
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What the frame-labels layer remembers between frames.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameLabelsState {
    /// Where the canvas is: the layer's own bounds.
    pub viewport: Viewport,
    /// The label areas the last paint drew, for the engine to hit-test.
    pub labels: Vec<(NodeId, [Point; 4])>,
}

impl Default for FrameLabelsState {
    fn default() -> Self {
        Self {
            viewport: Viewport::empty(),
            labels: Vec::new(),
        }
    }
}

/// What the layer reads from the session in one go.
struct Read {
    /// The document.
    doc: Arc<Document>,
    /// The page on it.
    page: NodeId,
    /// The camera.
    view: ViewState,
    /// What is selected.
    selection: Vec<NodeId>,
    /// What the pointer is over.
    hover: Option<NodeId>,
    /// Dev Mode's focus view: only this frame is labelled.
    focus: Option<NodeId>,
}

/// The session's state, read once.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        doc: ds.doc.clone(),
        page: ds.page,
        view: ds.view.clone(),
        selection: ds.selection.clone(),
        hover: ds.hover,
        focus: ds.focused(),
    })
}

/// The frame-labels layer: the names above the artboards, and the areas the
/// engine hit-tests them by.
///
/// A plain element rather than an entity, and that is the whole design: it is
/// mounted over the canvas and must be drawn again whenever the canvas is (a
/// pan moves every label on it), so it must not be cached the way an entity's
/// element is. The state it remembers between frames therefore lives in a cell
/// the canvas owns.
pub struct FrameLabelsLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// Where the canvas is, and what the last paint published.
    state: Rc<RefCell<FrameLabelsState>>,
}

impl FrameLabelsLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(session: Rc<RefCell<Session>>) -> Self {
        Self::with_state(session, Rc::new(RefCell::new(FrameLabelsState::default())))
    }

    /// A layer over the canvas with a state the canvas already owns, so the
    /// published labels can be read between frames.
    pub fn with_state(session: Rc<RefCell<Session>>, state: Rc<RefCell<FrameLabelsState>>) -> Self {
        Self { session, state }
    }

    /// The layer's state, for a canvas that owns it.
    pub fn state(&self) -> Rc<RefCell<FrameLabelsState>> {
        Rc::clone(&self.state)
    }

    /// The layer's element: the labels, drawn over the canvas.
    pub fn element(self) -> impl IntoElement {
        let prepaint_state = Rc::clone(&self.state);
        let paint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        div()
            .id("frame-labels-layer")
            .debug_selector(|| "frame-labels-layer".to_string())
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

/// Whether a frame at `q` (page corners) can show any part of its label in
/// `viewport`, its label sitting just outside it.
fn on_screen(q: &[Point; 4], view: &ViewState, viewport: Viewport) -> bool {
    let mut lo = GPoint {
        x: f32::INFINITY,
        y: f32::INFINITY,
    };
    let mut hi = GPoint {
        x: f32::NEG_INFINITY,
        y: f32::NEG_INFINITY,
    };
    for p in q {
        let s = page_to_screen(view, viewport, p.x, p.y);
        lo.x = lo.x.min(s.x);
        lo.y = lo.y.min(s.y);
        hi.x = hi.x.max(s.x);
        hi.y = hi.y.max(s.y);
    }
    // The label sits above the top edge and can run along it, so the frame is
    // given a margin before it counts as off-screen.
    const MARGIN: f32 = 20.0;
    hi.x + MARGIN >= viewport.origin.x
        && lo.x - MARGIN <= viewport.origin.x + viewport.size.0
        && hi.y + MARGIN >= viewport.origin.y
        && lo.y - MARGIN <= viewport.origin.y + viewport.size.1
}

/// Draw the labels and publish their areas to the engine.
fn paint(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<FrameLabelsState>>,
    window: &mut Window,
    app: &mut App,
) {
    let Some(r) = read(session) else { return };
    let viewport = state.borrow().viewport;
    let mut painter = LabelPainter {
        window,
        app,
        view: r.view.clone(),
        viewport,
        pal: Palette::new(),
    };
    let mut labels: Vec<(NodeId, [Point; 4])> = Vec::new();
    let ids: Vec<NodeId> = boards(&r.doc, r.page)
        .into_iter()
        .filter(|id| r.focus.is_none_or(|f| f == *id))
        .filter(|id| {
            r.doc.node(*id).is_some_and(|n| {
                n.kind.is_frame_like() || matches!(n.kind, NodeKind::Section { .. })
            })
        })
        .collect();
    // Frames first, sections last: a section's pill draws over the labels of
    // the frames inside it, so pressing where they overlap selects the section.
    let sections = |id: &NodeId| {
        r.doc
            .node(*id)
            .is_some_and(|n| matches!(n.kind, NodeKind::Section { .. }))
    };
    for id in ids
        .iter()
        .copied()
        .filter(|id| !sections(id))
        .chain(ids.iter().copied().filter(sections))
    {
        let Some(q) = node_quad(&r.doc, id) else {
            continue;
        };
        if !on_screen(&q, &r.view, viewport) {
            continue;
        }
        let selected = r.selection.contains(&id);
        let hovered = r.hover == Some(id);
        if let Some(label) = painter.draw(&r.doc, id, selected, hovered) {
            labels.push(label);
        }
    }
    state.borrow_mut().labels = labels.clone();
    session.borrow_mut().tool.labels = labels;
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A document with one layer of `kind`, named `name`, on its first page.
    fn doc_with_named(kind: NodeKind, name: &str) -> (Document, NodeId) {
        let mut doc = Document::new("frame-labels-test");
        let page = doc.first_page().expect("a new document has a page");
        let id = doc
            .create(page, kind, name, 0.0, 0.0, 100.0, 100.0)
            .expect("the layer can be created on a page");
        (doc, id)
    }

    /// A document with one layer of `kind` on its first page.
    fn doc_with(kind: NodeKind) -> (Document, NodeId) {
        doc_with_named(kind, "Layer")
    }

    /// The node `id` in `doc`.
    fn node<'a>(doc: &'a Document, id: NodeId) -> &'a Node {
        doc.node(id).expect("the node is in the document")
    }

    /// Whether two angles are the same direction, within float noise.
    fn same_angle(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-6
    }

    // --- the label edge -----------------------------------------------------

    #[test]
    fn an_upright_frame_labels_its_top_left_corner() {
        let e = label_edge(point(10.0, 20.0), point(110.0, 20.0), point(10.0, 70.0));
        assert_eq!(e.corner, point(10.0, 20.0), "the top-left corner");
        assert_eq!(e.angle, 0.0, "reading right along the top edge");
        assert_eq!(e.len, 100.0, "the edge's length");
    }

    #[test]
    fn a_quarter_turned_frame_reads_down_its_top_edge() {
        // Turned a quarter clockwise: local x points down, local y points left.
        let e = label_edge(point(0.0, 0.0), point(0.0, 100.0), point(-50.0, 0.0));
        assert_eq!(e.corner, point(0.0, 0.0), "the label starts at the corner");
        assert!(
            same_angle(e.angle, std::f32::consts::FRAC_PI_2),
            "reading down: {e:?}"
        );
        assert_eq!(e.len, 100.0, "the edge's length is the local width");
    }

    #[test]
    fn a_half_turned_frame_reads_back_along_its_bottom() {
        // Upside down: the top edge as seen is at the bottom, read leftwards.
        let e = label_edge(point(100.0, 50.0), point(0.0, 50.0), point(100.0, 0.0));
        assert_eq!(
            e.corner,
            point(100.0, 50.0),
            "the corner now at the bottom right"
        );
        assert!(
            same_angle(e.angle, std::f32::consts::PI),
            "reading left: {e:?}"
        );
        assert_eq!(e.len, 100.0);
    }

    #[test]
    fn a_three_quarter_turned_frame_reads_up_its_edge() {
        // Turned a quarter anticlockwise: local x points up, local y points right.
        let e = label_edge(point(0.0, 0.0), point(0.0, -100.0), point(50.0, 0.0));
        assert_eq!(e.corner, point(0.0, 0.0));
        assert!(
            same_angle(e.angle, -std::f32::consts::FRAC_PI_2),
            "reading up: {e:?}"
        );
        assert_eq!(e.len, 100.0);
    }

    #[test]
    fn a_mirrored_frame_reads_left_to_right() {
        // Flipped horizontally: the top edge runs right to left, so the label
        // starts at its left end and reads right.
        let e = label_edge(point(100.0, 0.0), point(0.0, 0.0), point(100.0, 50.0));
        assert_eq!(e.corner, point(0.0, 0.0), "the edge's left end");
        assert_eq!(e.angle, 0.0);
        assert_eq!(e.len, 100.0);
    }

    #[test]
    fn a_flipped_frame_labels_the_other_side() {
        // Flipped vertically: the edge as seen is the local bottom, and the
        // label sits above it.
        let e = label_edge(point(0.0, 50.0), point(100.0, 50.0), point(0.0, 0.0));
        assert_eq!(e.corner, point(0.0, 0.0), "the corner above the edge");
        assert_eq!(e.angle, 0.0);
        assert_eq!(e.len, 100.0);
    }

    #[test]
    fn a_zero_length_edge_keeps_the_corner() {
        let e = label_edge(point(5.0, 6.0), point(5.0, 6.0), point(5.0, 6.0));
        assert_eq!(
            e,
            LabelEdge {
                corner: point(5.0, 6.0),
                angle: 0.0,
                len: 0.0,
            },
            "nothing to read along, so no direction and no length"
        );
    }

    // --- the label text -----------------------------------------------------

    #[test]
    fn a_named_frame_shows_its_name() {
        let (doc, id) = doc_with_named(NodeKind::Frame, "Hero");
        assert_eq!(label_text(node(&doc, id)), "Hero");
    }

    #[test]
    fn an_unnamed_frame_shows_its_kind() {
        let (doc, id) = doc_with_named(NodeKind::Frame, "");
        assert_eq!(label_text(node(&doc, id)), "Frame", "the kind's label");
        let (doc, id) = doc_with_named(
            NodeKind::Section {
                contents_hidden: false,
            },
            "",
        );
        assert_eq!(label_text(node(&doc, id)), "Section");
    }

    // --- eliding ------------------------------------------------------------

    /// A width function for the elide tests: ten units a character.
    fn ten_a_char(s: &str) -> f32 {
        s.chars().count() as f32 * 10.0
    }

    #[test]
    fn short_text_is_unchanged() {
        assert_eq!(elide("Hero", 100.0, ten_a_char), "Hero");
        assert_eq!(
            elide("Hero", 40.0, ten_a_char),
            "Hero",
            "exactly fitting is not cut"
        );
    }

    #[test]
    fn long_text_is_cut_with_an_ellipsis() {
        let cut = elide("Hero section", 80.0, ten_a_char);
        assert_eq!(cut, "Hero se…", "as much as fits, then the ellipsis");
        assert!(ten_a_char(&cut) <= 80.0, "{cut}");
        assert_eq!(
            elide("abc", 0.0, ten_a_char),
            "…",
            "when nothing fits, the ellipsis alone"
        );
    }

    #[test]
    fn a_right_to_left_name_keeps_its_start() {
        // The logical start of a right-to-left name is on the right: the cut
        // keeps it, and the ellipsis lands at the visual end once shaped.
        let cut = elide("שלום עולם", 60.0, ten_a_char);
        assert!(cut.starts_with("שלום"), "{cut}");
        assert!(cut.ends_with('…'), "{cut}");
        assert!(ten_a_char(&cut) <= 60.0, "{cut}");
    }

    // --- emphasis -----------------------------------------------------------

    #[test]
    fn emphasis_follows_selection_and_hover() {
        let (doc, id) = doc_with(NodeKind::Frame);
        let n = node(&doc, id);
        assert_eq!(Emphasis::of(n, false, false), Emphasis::Normal);
        assert_eq!(Emphasis::of(n, false, true), Emphasis::Hovered);
        assert_eq!(Emphasis::of(n, true, false), Emphasis::Selected);
        assert_eq!(
            Emphasis::of(n, true, true),
            Emphasis::Selected,
            "selection wins over hover"
        );
    }

    #[test]
    fn a_component_is_emphasised_as_one() {
        let kinds = [
            NodeKind::Component {
                description: String::new(),
                props: Default::default(),
                prop_order: Vec::new(),
            },
            NodeKind::ComponentSet {
                description: String::new(),
            },
        ];
        for kind in kinds {
            let (doc, id) = doc_with(kind);
            let n = node(&doc, id);
            assert_eq!(Emphasis::of(n, false, false), Emphasis::Component);
            assert_eq!(
                Emphasis::of(n, true, true),
                Emphasis::Component,
                "even selected and hovered"
            );
        }
    }

    #[test]
    fn emphasis_picks_its_colour() {
        let pal = Palette::new();
        assert_eq!(Emphasis::Normal.colour(&pal), pal.ink_soft);
        assert_eq!(Emphasis::Hovered.colour(&pal), pal.accent);
        assert_eq!(Emphasis::Selected.colour(&pal), pal.accent);
        assert_eq!(Emphasis::Component.colour(&pal), pal.component);
        assert_ne!(
            Emphasis::Normal.colour(&pal),
            Emphasis::Hovered.colour(&pal)
        );
    }

    #[test]
    fn a_selected_section_pill_is_accented() {
        let pal = Palette::new();
        assert_eq!(Emphasis::Selected.fill(&pal), pal.accent);
        assert_eq!(Emphasis::Selected.ink(&pal), pal.white);
        assert_ne!(Emphasis::Normal.fill(&pal), pal.accent);
        assert_eq!(Emphasis::Normal.ink(&pal), pal.ink);
    }

    // --- frame statistics ---------------------------------------------------

    #[test]
    fn record_counts_one_frame_and_its_causes() {
        let mut s = FrameStats::default();
        s.record(&[]);
        s.record(&[("canvas.rs", 10), ("canvas.rs", 10)]);
        assert_eq!(s.frames, 2, "one frame per record");
        assert_eq!(
            s.causes(),
            json!([{"at": "canvas.rs:10", "count": 2}]),
            "each cause in the slice counts"
        );
    }

    #[test]
    fn times_reports_frames_mean_and_max() {
        let mut s = FrameStats::default();
        assert_eq!(
            s.times(),
            json!({"frames": 0, "meanMs": 0.0, "maxMs": 0.0}),
            "nothing timed yet"
        );
        s.timed(2.0);
        s.timed(4.0);
        s.timed(3.0);
        assert_eq!(
            s.times(),
            json!({"frames": 3, "meanMs": 3.0, "maxMs": 4.0}),
            "the reference's wording: frames, meanMs, maxMs"
        );
    }

    #[test]
    fn causes_lists_the_most_frequent_call_sites() {
        let mut s = FrameStats::default();
        s.record(&[("a.rs", 1), ("b.rs", 2)]);
        s.record(&[("a.rs", 1)]);
        assert_eq!(
            s.causes(),
            json!([{"at": "a.rs:1", "count": 2}, {"at": "b.rs:2", "count": 1}]),
            "most frequent first, each an at and a count"
        );
    }

    #[test]
    fn causes_keeps_only_the_top_twelve() {
        let mut s = FrameStats::default();
        // Site `line` is recorded `line + 1` times: 13 sites, 1 to 13.
        for line in 0..13u32 {
            for _ in 0..=line {
                s.record(&[("site.rs", line)]);
            }
        }
        let causes = s.causes();
        let list = causes.as_array().expect("a list of causes");
        assert_eq!(list.len(), 12, "only the most frequent twelve");
        assert_eq!(
            list[0]["at"],
            json!("site.rs:12"),
            "the most frequent first"
        );
        assert_eq!(list[0]["count"], json!(13));
        assert_eq!(list[11]["at"], json!("site.rs:1"), "the twelfth kept");
        assert!(
            list.iter().all(|c| c["at"] != json!("site.rs:0")),
            "the rarest is dropped"
        );
    }

    #[test]
    fn reset_forgets_everything() {
        let mut s = FrameStats::default();
        s.record(&[("a.rs", 1)]);
        s.timed(5.0);
        s.reset();
        assert_eq!(s, FrameStats::default());
        assert_eq!(s.times(), json!({"frames": 0, "meanMs": 0.0, "maxMs": 0.0}));
        assert_eq!(s.causes(), json!([]));
    }
}
