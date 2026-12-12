//! The canvas cursors: what the pointer shows, and the glyphs the canvas draws for it.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/cursors.rs`, which is the
//! specification: every engine cursor as a system cursor or as a small glyph
//! drawn at the pointer (the rotate arc turned to its corner, the pen's states,
//! the eyedropper, the comment pin, the shape and Text tools' crosshair, the ink
//! tools' round tip), each glyph's geometry, and which tool or gesture chooses
//! it.
//!
//! # What chooses the cursor
//!
//! The *engine* decides which [`Cursor`] a tool, a hovered layer, a modifier or
//! vector edit mode asks for, and publishes it in `Session::tool_info`'s
//! overlay. This layer only turns that cursor into something the pointer shows
//! ([`of`]), and puts the canvas's own gestures in front of it: panning
//! (Space or the middle button, the open hand and the closed one while a button
//! is down) and the zoom tool ([`on_canvas`]). The ink tools' tip is then sized
//! from the engine's own ink (`Session::ink_tip`, [`ink`]).
//!
//! # It writes nothing
//!
//! A cursor is pure presentation: this layer reads the session and paints. It
//! runs no command, changes no document, and owns no persisted property, so
//! there is no ownership question to answer and nothing here reaches
//! `lamine.yaml` or the authored source.
//!
//! # Where GPUI cannot be egui
//!
//! GPUI has no way to hide the system pointer, so a drawn glyph always keeps
//! the arrow under it ([`Shown::style`]) -- exactly what figcraft does where
//! the platform cannot hide the pointer either (`can_hide_pointer` false). Its
//! [`CursorStyle`] also has no `Move`, `ZoomIn` or `ZoomOut`: a move cursor and
//! the zoom tool show the arrow, where figcraft shows those system cursors.
//! The eyedropper's sampled swatch ([`sampled_swatch`]) needs the colour under
//! the pointer, which Spool's canvas does not sample, so it is drawn only when
//! a caller has a colour to give it.
#![allow(dead_code)] // Until canvas.rs mounts the layer: nothing outside the tests calls it yet.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_engine::tools::{Cursor, PenCursor};
use figcraft_engine::{Session, ViewState};
use gpui::{
    canvas, div, point, px, rgba, size, Bounds, Corners, CursorStyle, Edges, Hitbox,
    HitboxBehavior, Hsla, InteractiveElement, IntoElement, PaintQuad, ParentElement, PathBuilder,
    Pixels, Point as GPoint, Styled, Window,
};

use super::{engine_color, screen_to_page, Viewport};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// How far the crosshair's arms reach from the pointer, in logical points.
pub const CROSSHAIR_REACH: f32 = 11.0;
/// The clear gap the crosshair leaves around the pointer, so its pixel stays visible.
pub const CROSSHAIR_GAP: f32 = 3.0;

/// The smallest dot the ink cursor draws (radius, points): a hairline still shows.
pub const MIN_DOT: f32 = 1.5;
/// The largest dot the ink cursor draws: a wide stroke zoomed in doesn't cover the view.
pub const MAX_DOT: f32 = 128.0;

/// How far the sampled swatch sits from the pointer, down and right.
pub const SWATCH_OFFSET: f32 = 16.0;
/// The sampled swatch's radius.
pub const SWATCH_RADIUS: f32 = 8.0;

/// The rotate arc's radius about its centre, which is that far behind the pointer.
const ROTATE_RADIUS: f32 = 11.0;
/// Half the rotate arc's sweep, in radians.
const ROTATE_HALF: f32 = 0.8;

/// The light edge under a glyph's dark line, and the line itself.
const EDGE_WIDTH: f32 = 3.5;
const INK_WIDTH: f32 = 1.5;
/// The crosshair's edge is wider than a line's: its arms are short and stand alone.
const CROSSHAIR_EDGE: f32 = 4.0;

/// The code-drawn icons' box, and the point in it that sits on the pointer.
pub const ICON_SIZE: f32 = 16.0;
/// The eyedropper's tip and the comment pin's tail, in the icon's 16 px box.
pub const ICON_HOT_SPOT: GPoint<f32> = GPoint { x: 2.5, y: 13.5 };

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// A cursor the canvas draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Glyph {
    /// A curved double arrow about the direction (degrees, 0 = right, 90 = down) from the box's
    /// centre to the corner.
    Rotate(f32),
    Pen(PenCursor),
    /// An arrow over a Bezier handle: filled for the handle and the one across its point,
    /// outlined (`one`, Alt) for this handle alone.
    Handle {
        one: bool,
    },
    Eyedropper,
    Comment,
    /// A plus open at the centre, for the shape and Text tools.
    Crosshair,
    /// The ink tools' tip: a dot of `radius` in the ink's colour, ringed light and dark so it
    /// shows on any page; no colour (the Eraser) draws just the ring.
    Dot {
        color: Option<Hsla>,
        radius: f32,
    },
}

/// What the pointer shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shown {
    System(CursorStyle),
    Drawn(Glyph),
}

/// The system's two-headed arrow nearest a resize along `degrees` (0 = horizontal, 90 = vertical;
/// screen angles, so 45 runs from the top left to the bottom right).
pub fn resize_style(degrees: f64) -> CursorStyle {
    let a = degrees.rem_euclid(180.0);
    if !(22.5..157.5).contains(&a) {
        CursorStyle::ResizeLeftRight
    } else if a < 67.5 {
        CursorStyle::ResizeUpLeftDownRight
    } else if a < 112.5 {
        CursorStyle::ResizeUpDown
    } else {
        CursorStyle::ResizeUpRightDownLeft
    }
}

/// What shows for the engine's `cursor`.
pub fn of(cursor: Cursor) -> Shown {
    use Shown::{Drawn, System};
    match cursor {
        Cursor::Default => System(CursorStyle::Arrow),
        Cursor::Crosshair => Drawn(Glyph::Crosshair),
        // GPUI has no move cursor; the arrow is the nearest.
        Cursor::Move => System(CursorStyle::Arrow),
        Cursor::Resize(a) if a.is_finite() => System(resize_style(a)),
        Cursor::Resize(_) => System(CursorStyle::Arrow),
        Cursor::Rotate(a) => Drawn(Glyph::Rotate(if a.is_finite() {
            a.rem_euclid(360.0) as f32
        } else {
            0.0
        })),
        Cursor::Grab => System(CursorStyle::OpenHand),
        Cursor::Grabbing => System(CursorStyle::ClosedHand),
        Cursor::Text => System(CursorStyle::IBeam),
        Cursor::Pen(p) => Drawn(Glyph::Pen(p)),
        Cursor::Copy => System(CursorStyle::DragCopy),
        Cursor::Pointer => System(CursorStyle::PointingHand),
        Cursor::Eyedropper => Drawn(Glyph::Eyedropper),
        Cursor::Comment => Drawn(Glyph::Comment),
        // The canvas gives it the tool's colour and width (`ink_tip`); this is the fallback.
        Cursor::Ink => ink((Some(figcraft_doc::color::Color::BLACK), 0.0)),
        Cursor::NotAllowed => System(CursorStyle::OperationNotAllowed),
        Cursor::Handle { one } => Drawn(Glyph::Handle { one }),
    }
}

/// What shows on the canvas: panning (Space or the middle button: the open hand, closed while a
/// button is down) and the zoom tool come before the tool's cursor.
///
/// The zoom tool's magnifier has no GPUI cursor, so it shows the arrow; the accent rectangle
/// drawn for its drag is what says it is the zoom tool.
pub fn on_canvas(
    panning: bool,
    button_down: bool,
    zoom_out: Option<bool>,
    cursor: Cursor,
) -> Shown {
    match (panning, zoom_out) {
        (true, _) => Shown::System(if button_down {
            CursorStyle::ClosedHand
        } else {
            CursorStyle::OpenHand
        }),
        (false, Some(_)) => Shown::System(CursorStyle::Arrow),
        (false, None) => of(cursor),
    }
}

/// The ink cursor's radius for a tip width on screen, in points ([`MIN_DOT`]..[`MAX_DOT`]).
pub fn ink_radius(width: f64) -> f32 {
    if width.is_finite() {
        (width as f32 / 2.0).clamp(MIN_DOT, MAX_DOT)
    } else {
        MIN_DOT
    }
}

/// The ink cursor for tip `(colour, width on screen)` ([`Session::ink_tip`]).
pub fn ink(tip: (Option<figcraft_doc::color::Color>, f64)) -> Shown {
    Shown::Drawn(Glyph::Dot {
        color: tip.0.map(engine_color),
        radius: ink_radius(tip.1),
    })
}

impl Shown {
    /// The system cursor to ask for.
    ///
    /// GPUI cannot hide the pointer under a drawn glyph, so a drawn one asks for the arrow --
    /// the same pointer figcraft keeps where the platform cannot hide it.
    pub fn style(self) -> CursorStyle {
        match self {
            Shown::System(style) => style,
            Shown::Drawn(_) => CursorStyle::Arrow,
        }
    }

    /// A name for it, for a diagnostics line (`ui.inspect`): the CSS cursor names where there is
    /// one, and the drawn ones' own names.
    pub fn name(self) -> String {
        match self {
            Shown::System(style) => system_name(style).to_string(),
            Shown::Drawn(Glyph::Rotate(a)) => format!("rotate {}", a.round()),
            Shown::Drawn(Glyph::Pen(PenCursor::New)) => "pen".into(),
            Shown::Drawn(Glyph::Pen(PenCursor::Close)) => "pen-close".into(),
            Shown::Drawn(Glyph::Pen(PenCursor::Add)) => "pen-add".into(),
            Shown::Drawn(Glyph::Pen(PenCursor::Bend)) => "pen-bend".into(),
            Shown::Drawn(Glyph::Pen(PenCursor::Delete)) => "pen-delete".into(),
            Shown::Drawn(Glyph::Handle { one: false }) => "handle".into(),
            Shown::Drawn(Glyph::Handle { one: true }) => "handle-one".into(),
            Shown::Drawn(Glyph::Eyedropper) => "eyedropper".into(),
            Shown::Drawn(Glyph::Comment) => "comment".into(),
            Shown::Drawn(Glyph::Crosshair) => "crosshair".into(),
            Shown::Drawn(Glyph::Dot { .. }) => "ink".into(),
        }
    }

    /// Ask for the system cursor and draw the glyph, if it is one, at `at`.
    pub fn show(self, window: &mut Window, hitbox: Option<&Hitbox>, at: GPoint<f32>) {
        if let Some(hitbox) = hitbox {
            window.set_cursor_style(self.style(), hitbox);
        }
        if let Shown::Drawn(glyph) = self {
            paint(window, at, glyph);
        }
    }
}

/// The CSS cursor name GPUI's style is nearest, for [`Shown::name`].
fn system_name(style: CursorStyle) -> &'static str {
    match style {
        CursorStyle::Arrow => "default",
        CursorStyle::IBeam => "text",
        CursorStyle::Crosshair => "crosshair",
        CursorStyle::OpenHand => "grab",
        CursorStyle::ClosedHand => "grabbing",
        CursorStyle::PointingHand => "pointer",
        CursorStyle::ResizeLeftRight => "ew-resize",
        CursorStyle::ResizeUpDown => "ns-resize",
        // Up-left to down-right is the north-west/south-east axis.
        CursorStyle::ResizeUpLeftDownRight => "nwse-resize",
        CursorStyle::ResizeUpRightDownLeft => "nesw-resize",
        CursorStyle::DragCopy => "copy",
        CursorStyle::OperationNotAllowed => "not-allowed",
        _ => "other",
    }
}

// ---------------------------------------------------------------------------
// The glyphs' geometry
// ---------------------------------------------------------------------------

/// The dark line of a glyph, over a light edge: readable on any page and artwork.
pub fn ink_colour() -> Hsla {
    Hsla::from(rgba(0x1e1e1eff))
}

/// The light edge under the ink.
fn edge() -> Hsla {
    Hsla::from(rgba(0xffffffff))
}

/// Points of the arc of radius `r` about `c` from angle `a0` to `a1` (radians), in twelve steps.
pub fn arc(c: GPoint<f32>, r: f32, a0: f32, a1: f32) -> Vec<GPoint<f32>> {
    (0..=12)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / 12.0;
            point(c.x + a.cos() * r, c.y + a.sin() * r)
        })
        .collect()
}

/// An arc whose step count follows its length and radius, for the code-drawn icons.
fn arc_pts(c: GPoint<f32>, r: f32, a0: f32, a1: f32) -> Vec<GPoint<f32>> {
    let n = ((a1 - a0).abs() * r * 1.5).ceil().clamp(6.0, 48.0) as usize;
    (0..=n)
        .map(|i| {
            let a = a0 + (a1 - a0) * i as f32 / n as f32;
            point(c.x + a.cos() * r, c.y + a.sin() * r)
        })
        .collect()
}

/// A capsule (stadium) outline from `a` to `b` with radius `r`.
pub fn capsule(a: GPoint<f32>, b: GPoint<f32>, r: f32) -> Vec<GPoint<f32>> {
    let th = (b.y - a.y).atan2(b.x - a.x);
    let mut out = arc_pts(
        b,
        r,
        th - std::f32::consts::FRAC_PI_2,
        th + std::f32::consts::FRAC_PI_2,
    );
    out.extend(arc_pts(
        a,
        r,
        th + std::f32::consts::FRAC_PI_2,
        th + 3.0 * std::f32::consts::FRAC_PI_2,
    ));
    out
}

/// The rotate arc's centre: `at` minus the direction's radius, so the arc bulges through the
/// pointer.
fn rotate_centre(at: GPoint<f32>, degrees: f32) -> GPoint<f32> {
    let d = degrees.to_radians();
    point(
        at.x - d.cos() * ROTATE_RADIUS,
        at.y - d.sin() * ROTATE_RADIUS,
    )
}

/// The rotate glyph's arc, through the pointer.
pub fn rotate_arc(at: GPoint<f32>, degrees: f32) -> Vec<GPoint<f32>> {
    let d = degrees.to_radians();
    arc(
        rotate_centre(at, degrees),
        ROTATE_RADIUS,
        d - ROTATE_HALF,
        d + ROTATE_HALF,
    )
}

/// The rotate glyph's two arrowheads, along the arc at its ends and pointing onwards.
pub fn rotate_heads(at: GPoint<f32>, degrees: f32) -> [Vec<GPoint<f32>>; 2] {
    let d = degrees.to_radians();
    let c = rotate_centre(at, degrees);
    [
        rotate_head(c, d - ROTATE_HALF, -1.0),
        rotate_head(c, d + ROTATE_HALF, 1.0),
    ]
}

fn rotate_head(c: GPoint<f32>, end: f32, sign: f32) -> Vec<GPoint<f32>> {
    let tip = point(
        c.x + end.cos() * ROTATE_RADIUS,
        c.y + end.sin() * ROTATE_RADIUS,
    );
    // Along the arc at its end, and out from it.
    let t = point(-end.sin() * sign, end.cos() * sign);
    let n = point(end.cos(), end.sin());
    vec![
        point(tip.x - t.x * 4.5 + n.x * 3.5, tip.y - t.y * 4.5 + n.y * 3.5),
        point(tip.x + t.x, tip.y + t.y),
        point(tip.x - t.x * 4.5 - n.x * 3.5, tip.y - t.y * 4.5 - n.y * 3.5),
    ]
}

/// The crosshair's four arms, open at the pointer.
pub fn crosshair_arms(at: GPoint<f32>) -> [[GPoint<f32>; 2]; 4] {
    let (gap, reach) = (CROSSHAIR_GAP, CROSSHAIR_REACH);
    [
        [point(at.x - reach, at.y), point(at.x - gap, at.y)],
        [point(at.x + gap, at.y), point(at.x + reach, at.y)],
        [point(at.x, at.y - reach), point(at.x, at.y - gap)],
        [point(at.x, at.y + gap), point(at.x, at.y + reach)],
    ]
}

/// The pen glyph's cross, open at the pointer.
pub fn pen_cross(at: GPoint<f32>) -> [[GPoint<f32>; 2]; 4] {
    [
        [point(at.x - 8.0, at.y), point(at.x - 2.5, at.y)],
        [point(at.x + 2.5, at.y), point(at.x + 8.0, at.y)],
        [point(at.x, at.y - 8.0), point(at.x, at.y - 2.5)],
        [point(at.x, at.y + 2.5), point(at.x, at.y + 8.0)],
    ]
}

/// The pen glyph's click mark, at the cross's lower right: what a click does there.
pub fn pen_mark(at: GPoint<f32>, state: PenCursor) -> Vec<Vec<GPoint<f32>>> {
    let b = point(at.x + 10.0, at.y + 10.0);
    match state {
        PenCursor::New => Vec::new(),
        PenCursor::Close => {
            let mut ring = arc(b, 3.0, 0.0, std::f32::consts::TAU);
            ring.push(point(b.x + 3.0, b.y));
            vec![ring]
        }
        PenCursor::Add => vec![
            vec![point(b.x - 3.5, b.y), point(b.x + 3.5, b.y)],
            vec![point(b.x, b.y - 3.5), point(b.x, b.y + 3.5)],
        ],
        PenCursor::Bend => vec![arc(
            point(b.x - 3.5, b.y + 3.5),
            7.0,
            -std::f32::consts::FRAC_PI_2,
            0.0,
        )],
        PenCursor::Delete => vec![vec![point(b.x - 3.5, b.y), point(b.x + 3.5, b.y)]],
    }
}

/// The handle glyph's triangle: its tip on the pointer, leaning left.
pub fn handle_arrow(at: GPoint<f32>) -> [GPoint<f32>; 3] {
    [at, point(at.x, at.y + 13.5), point(at.x + 9.5, at.y + 9.5)]
}

/// The sampled swatch's centre, down and right of the pointer.
pub fn swatch_centre(at: GPoint<f32>) -> GPoint<f32> {
    point(at.x + SWATCH_OFFSET, at.y + SWATCH_OFFSET)
}

/// The top-left of a 16 px icon whose hot spot is on the pointer.
pub fn icon_origin(at: GPoint<f32>) -> GPoint<f32> {
    point(at.x - ICON_HOT_SPOT.x, at.y - ICON_HOT_SPOT.y)
}

/// The eyedropper icon's strokes, in its 16 px box: the dropper's body, its bulb, and the line
/// across it. The tip at `(2.5, 13.5)` is the hot spot.
pub fn eyedropper_parts() -> Vec<(Vec<GPoint<f32>>, bool)> {
    vec![
        (
            vec![
                point(2.5, 13.5),
                point(3.0, 11.0),
                point(8.5, 5.5),
                point(10.5, 7.5),
                point(5.0, 13.0),
            ],
            true,
        ),
        (capsule(point(10.5, 5.5), point(12.0, 4.0), 1.6), true),
        (vec![point(7.5, 4.5), point(11.5, 8.5)], false),
    ]
}

/// The comment pin's stroke, in its 16 px box: a circle with a tail to the hot spot at
/// `(2.5, 13.5)`.
pub fn comment_parts() -> Vec<(Vec<GPoint<f32>>, bool)> {
    let mut pin = arc_pts(point(8.5, 7.5), 5.0, 2.75, std::f32::consts::TAU + 1.95);
    pin.push(point(2.5, 13.5));
    vec![(pin, true)]
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// The cursor glyphs' painter: GPUI primitives out.
struct CursorPainter<'a> {
    window: &'a mut Window,
}

impl CursorPainter<'_> {
    /// A straight line.
    fn line(&mut self, a: GPoint<f32>, b: GPoint<f32>, width: f32, colour: Hsla) {
        self.polyline(&[a, b], width, colour, false);
    }

    /// A polyline through window points.
    fn polyline(&mut self, pts: &[GPoint<f32>], width: f32, colour: Hsla, close: bool) {
        if pts.len() < 2 || !(width.is_finite() && width > 0.0) {
            return;
        }
        let mut path = PathBuilder::stroke(px(width));
        if let Some(first) = pts.first() {
            path.move_to(point(px(first.x), px(first.y)));
            for p in &pts[1..] {
                path.line_to(point(px(p.x), px(p.y)));
            }
            if close {
                path.close();
            }
            if let Ok(path) = path.build() {
                self.window.paint_path(path, colour);
            }
        }
    }

    /// A filled polygon.
    fn fill(&mut self, pts: &[GPoint<f32>], colour: Hsla) {
        if pts.len() < 3 {
            return;
        }
        let pixels: Vec<GPoint<Pixels>> = pts.iter().map(|p| point(px(p.x), px(p.y))).collect();
        let mut path = PathBuilder::fill();
        path.add_polygon(&pixels, true);
        if let Ok(path) = path.build() {
            self.window.paint_path(path, colour);
        }
    }

    /// A filled disc.
    fn disc(&mut self, at: GPoint<f32>, radius: f32, colour: Hsla) {
        if !(radius.is_finite() && radius > 0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds: Bounds::centered_at(
                point(px(at.x), px(at.y)),
                size(px(radius * 2.0), px(radius * 2.0)),
            ),
            corner_radii: Corners::all(px(radius)),
            background: colour.into(),
            border_widths: Edges::all(px(0.0)),
            border_color: colour.alpha(0.0),
            border_style: Default::default(),
        });
    }

    /// A ring `width` thick.
    fn ring(&mut self, at: GPoint<f32>, radius: f32, width: f32, colour: Hsla) {
        if !(radius.is_finite() && radius > 0.0 && width.is_finite() && width > 0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds: Bounds::centered_at(
                point(px(at.x), px(at.y)),
                size(px(radius * 2.0), px(radius * 2.0)),
            ),
            corner_radii: Corners::all(px(radius)),
            background: colour.alpha(0.0).into(),
            border_widths: Edges::all(px(width)),
            border_color: colour,
            border_style: Default::default(),
        });
    }

    /// A glyph line: the light edge under the dark ink.
    fn edged(&mut self, pts: &[GPoint<f32>], close: bool) {
        self.polyline(pts, EDGE_WIDTH, edge(), close);
        self.polyline(pts, INK_WIDTH, ink_colour(), close);
    }

    /// Draw `glyph` with its hot spot at `at`.
    fn glyph(&mut self, at: GPoint<f32>, glyph: Glyph) {
        match glyph {
            Glyph::Rotate(degrees) => {
                // An arc bulging away from the box, through the pointer, with an arrowhead at
                // each end.
                let degrees = if degrees.is_finite() { degrees } else { 0.0 };
                self.edged(&rotate_arc(at, degrees), false);
                for head in rotate_heads(at, degrees) {
                    self.edged(&head, false);
                }
            }
            Glyph::Crosshair => {
                // A plus centred on the pointer, open at the centre so its pixel stays visible;
                // the light edge goes under both arms of each line first, then the dark line.
                let arms = crosshair_arms(at);
                for [a, b] in arms {
                    self.line(a, b, CROSSHAIR_EDGE, edge());
                }
                for [a, b] in arms {
                    self.line(a, b, INK_WIDTH, ink_colour());
                }
            }
            Glyph::Pen(state) => {
                for [a, b] in pen_cross(at) {
                    self.edged(&[a, b], false);
                }
                for mark in pen_mark(at, state) {
                    self.edged(&mark, false);
                }
            }
            Glyph::Handle { one } => {
                // A triangle with its tip on the pointer, leaning left; filled dark, or
                // outlined when the handle moves alone (Alt).
                let arrow = handle_arrow(at);
                self.fill(&arrow, if one { edge() } else { ink_colour() });
                self.polyline(&arrow, 2.5, edge(), true);
                let mut outline = arrow.to_vec();
                outline.push(at);
                self.polyline(&outline, 1.0, ink_colour(), false);
            }
            Glyph::Dot {
                color: Some(colour),
                radius,
            } => {
                self.disc(at, radius, colour);
                self.ring(at, radius + 0.5, 1.0, edge());
                self.ring(at, radius + 1.5, 1.0, ink_colour());
            }
            Glyph::Dot {
                color: None,
                radius,
            } => {
                // The Eraser: just the ring, light then dark.
                self.ring(at, radius, 3.0, edge());
                self.ring(at, radius, 1.0, ink_colour());
            }
            Glyph::Eyedropper => self.icon(at, &eyedropper_parts()),
            Glyph::Comment => self.icon(at, &comment_parts()),
        }
    }

    /// A code-drawn icon: its strokes in the light edge at four one-point offsets, then in ink.
    fn icon(&mut self, at: GPoint<f32>, parts: &[(Vec<GPoint<f32>>, bool)]) {
        let o = icon_origin(at);
        for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)] {
            for (pts, close) in parts {
                let shifted: Vec<GPoint<f32>> = pts
                    .iter()
                    .map(|p| point(o.x + p.x + dx, o.y + p.y + dy))
                    .collect();
                self.polyline(&shifted, 1.0, edge(), *close);
            }
        }
        for (pts, close) in parts {
            let shifted: Vec<GPoint<f32>> =
                pts.iter().map(|p| point(o.x + p.x, o.y + p.y)).collect();
            self.polyline(&shifted, 1.0, ink_colour(), *close);
        }
    }
}

/// Draw `glyph` with its hot spot at `at`.
pub fn paint(window: &mut Window, at: GPoint<f32>, glyph: Glyph) {
    CursorPainter { window }.glyph(at, glyph);
}

/// The colour sampled under the eyedropper, in a swatch down and right of the pointer.
pub fn sampled_swatch(window: &mut Window, at: GPoint<f32>, colour: Hsla) {
    let mut painter = CursorPainter { window };
    let c = swatch_centre(at);
    painter.disc(c, SWATCH_RADIUS + 2.0, ink_colour());
    painter.disc(c, SWATCH_RADIUS + 1.0, edge());
    painter.disc(c, SWATCH_RADIUS, colour);
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What the cursor layer remembers between frames.
#[derive(Clone, Debug)]
pub struct CursorState {
    /// Where the canvas is: the layer's own bounds.
    pub viewport: Viewport,
    /// The hitbox the cursor style is set on.
    pub hitbox: Option<Hitbox>,
    /// Whether the canvas is being panned (Space held, or the middle button down).
    pub panning: bool,
    /// Whether a mouse button is down: panning shows the closed hand then.
    pub button_down: bool,
    /// The zoom tool: `Some(true)` zooms out (Alt).
    pub zoom_tool: Option<bool>,
    /// What the last frame showed, for diagnostics and tests.
    pub shown: Option<Shown>,
}

impl Default for CursorState {
    fn default() -> Self {
        Self {
            viewport: Viewport::empty(),
            hitbox: None,
            panning: false,
            button_down: false,
            zoom_tool: None,
            shown: None,
        }
    }
}

/// What the layer reads from the session in one go.
struct Read {
    /// The camera.
    view: ViewState,
    /// The cursor the engine chose: its tool, the hovered layer, the modifiers and vector edit.
    cursor: Cursor,
}

/// The session's state, read once.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        view: ds.view.clone(),
        cursor: session.tool.overlay.cursor,
    })
}

/// The cursor layer: the pointer's glyph over the canvas, and the system cursor it asks for.
///
/// A plain element rather than an entity, and that is the whole design: it is mounted over the
/// canvas and must be drawn again whenever the canvas is (a pan moves the pointer's glyph with
/// everything else), so it must not be cached the way an entity's element is. The state it
/// remembers between frames -- and the panning and zoom flags the canvas sets on it -- lives in
/// a cell the canvas owns.
pub struct CursorsLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// Where the canvas is, and what the pointer is doing.
    state: Rc<RefCell<CursorState>>,
}

impl CursorsLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(session: Rc<RefCell<Session>>, state: Rc<RefCell<CursorState>>) -> Self {
        Self { session, state }
    }

    /// The layer's state, for a canvas that owns it.
    pub fn state(&self) -> Rc<RefCell<CursorState>> {
        Rc::clone(&self.state)
    }

    /// The layer's element: the glyph, painted over the canvas.
    pub fn element(self) -> impl IntoElement {
        let prepaint_state = Rc::clone(&self.state);
        let paint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        div()
            .id("cursors-layer")
            .debug_selector(|| "cursors-layer".to_string())
            .absolute()
            .size_full()
            .child(
                canvas(
                    move |bounds, window, _app| {
                        // The layer's own hitbox: it is on top, and a Normal hitbox over another
                        // element does not stop that element's mouse events or hover.
                        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                        let mut state = prepaint_state.borrow_mut();
                        state.viewport = Viewport::new(bounds);
                        state.hitbox = Some(hitbox);
                        bounds
                    },
                    move |_bounds, _prepainted, window, _app| {
                        paint_layer(&paint_session, &paint_state, window);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// Choose the pointer's cursor for where it is, ask the window for it, and draw its glyph.
fn paint_layer(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<CursorState>>,
    window: &mut Window,
) {
    let Some(r) = read(session) else { return };
    let (viewport, hitbox, panning, button_down, zoom_tool) = {
        let state = state.borrow();
        (
            state.viewport,
            state.hitbox.clone(),
            state.panning,
            state.button_down,
            state.zoom_tool,
        )
    };
    let pointer = window.mouse_position();
    let at = point(f32::from(pointer.x), f32::from(pointer.y));
    if !viewport.contains(at) {
        state.borrow_mut().shown = None;
        return;
    }
    let mut shown = on_canvas(panning, button_down, zoom_tool, r.cursor);
    if matches!(shown, Shown::Drawn(Glyph::Dot { .. })) {
        // The ink tools' tip is the engine's: its colour and its width on screen.
        if let Some(tip) = session
            .borrow()
            .ink_tip(screen_to_page(&r.view, viewport, at), r.view.zoom)
        {
            shown = ink(tip);
        }
    }
    if let Some(hitbox) = hitbox.as_ref() {
        window.set_cursor_style(shown.style(), hitbox);
    }
    if let Shown::Drawn(glyph) = shown {
        paint(window, at, glyph);
    }
    state.borrow_mut().shown = Some(shown);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::Document;
    use figcraft_engine::tools::ToolId;
    use figcraft_geom::Point;
    use gpui::{
        Context, Entity, Modifiers, MouseButton, Render, TestAppContext, VisualTestContext,
    };

    /// The distance from `p` to the segment `a`-`b`.
    fn distance_to_segment(p: GPoint<f32>, a: GPoint<f32>, b: GPoint<f32>) -> f32 {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len_sq = dx * dx + dy * dy;
        let t = if len_sq > 1e-6 {
            (((p.x - a.x) * dx + (p.y - a.y) * dy) / len_sq).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let (x, y) = (a.x + dx * t, a.y + dy * t);
        ((p.x - x).powi(2) + (p.y - y).powi(2)).sqrt()
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    // --- the choice --------------------------------------------------------

    #[test]
    fn every_engine_cursor_has_a_style_or_a_glyph() {
        use Cursor::*;
        let pen = PenCursor::New;
        type Row = (Cursor, Shown, &'static str);
        let rows: Vec<Row> = vec![
            (Default, Shown::System(CursorStyle::Arrow), "default"),
            (Crosshair, Shown::Drawn(Glyph::Crosshair), "crosshair"),
            (Move, Shown::System(CursorStyle::Arrow), "default"),
            (
                Resize(0.0),
                Shown::System(CursorStyle::ResizeLeftRight),
                "ew-resize",
            ),
            (
                Resize(45.0),
                Shown::System(CursorStyle::ResizeUpLeftDownRight),
                "nwse-resize",
            ),
            (
                Resize(90.0),
                Shown::System(CursorStyle::ResizeUpDown),
                "ns-resize",
            ),
            (
                Resize(135.0),
                Shown::System(CursorStyle::ResizeUpRightDownLeft),
                "nesw-resize",
            ),
            (
                Resize(f64::NAN),
                Shown::System(CursorStyle::Arrow),
                "default",
            ),
            (Rotate(45.0), Shown::Drawn(Glyph::Rotate(45.0)), "rotate 45"),
            (
                Rotate(-45.0),
                Shown::Drawn(Glyph::Rotate(315.0)),
                "rotate 315",
            ),
            (
                Rotate(f64::NAN),
                Shown::Drawn(Glyph::Rotate(0.0)),
                "rotate 0",
            ),
            (Grab, Shown::System(CursorStyle::OpenHand), "grab"),
            (Grabbing, Shown::System(CursorStyle::ClosedHand), "grabbing"),
            (Text, Shown::System(CursorStyle::IBeam), "text"),
            (Pen(pen), Shown::Drawn(Glyph::Pen(pen)), "pen"),
            (Copy, Shown::System(CursorStyle::DragCopy), "copy"),
            (Pointer, Shown::System(CursorStyle::PointingHand), "pointer"),
            (Eyedropper, Shown::Drawn(Glyph::Eyedropper), "eyedropper"),
            (Comment, Shown::Drawn(Glyph::Comment), "comment"),
            (
                Handle { one: false },
                Shown::Drawn(Glyph::Handle { one: false }),
                "handle",
            ),
            (
                Handle { one: true },
                Shown::Drawn(Glyph::Handle { one: true }),
                "handle-one",
            ),
            (
                NotAllowed,
                Shown::System(CursorStyle::OperationNotAllowed),
                "not-allowed",
            ),
        ];
        for (cursor, shown, name) in rows {
            assert_eq!(of(cursor), shown, "{cursor:?}");
            assert_eq!(shown.name(), name, "{cursor:?}");
        }
        // Ink is a dot the canvas sizes: black at the smallest radius until the tip replaces it.
        let shown = of(Cursor::Ink);
        assert_eq!(
            shown,
            Shown::Drawn(Glyph::Dot {
                color: Some(engine_color(figcraft_doc::color::Color::BLACK)),
                radius: MIN_DOT,
            })
        );
        assert_eq!(shown.name(), "ink");
    }

    #[test]
    fn a_resize_picks_the_nearest_two_headed_arrow() {
        assert_eq!(resize_style(0.0), CursorStyle::ResizeLeftRight);
        assert_eq!(resize_style(22.4), CursorStyle::ResizeLeftRight);
        assert_eq!(resize_style(22.5), CursorStyle::ResizeUpLeftDownRight);
        assert_eq!(resize_style(67.5), CursorStyle::ResizeUpDown);
        assert_eq!(resize_style(90.0), CursorStyle::ResizeUpDown);
        assert_eq!(resize_style(112.5), CursorStyle::ResizeUpRightDownLeft);
        assert_eq!(resize_style(135.0), CursorStyle::ResizeUpRightDownLeft);
        assert_eq!(resize_style(180.0), CursorStyle::ResizeLeftRight);
        assert_eq!(resize_style(360.0), resize_style(0.0));
        assert_eq!(resize_style(-90.0), CursorStyle::ResizeUpDown);
    }

    #[test]
    fn panning_comes_before_the_tools_cursor() {
        let rotate = Cursor::Rotate(45.0);
        let rows = [
            (
                true,
                false,
                None,
                rotate,
                Shown::System(CursorStyle::OpenHand),
            ),
            (
                true,
                true,
                None,
                rotate,
                Shown::System(CursorStyle::ClosedHand),
            ),
            (
                true,
                false,
                Some(false),
                rotate,
                Shown::System(CursorStyle::OpenHand),
            ),
            // The zoom tool has no GPUI cursor: the arrow, in place of the tool's cursor.
            (
                false,
                false,
                Some(false),
                rotate,
                Shown::System(CursorStyle::Arrow),
            ),
            (
                false,
                false,
                Some(true),
                rotate,
                Shown::System(CursorStyle::Arrow),
            ),
            (
                false,
                false,
                None,
                rotate,
                Shown::Drawn(Glyph::Rotate(45.0)),
            ),
        ];
        for (panning, down, zoom, cursor, want) in rows {
            assert_eq!(
                on_canvas(panning, down, zoom, cursor),
                want,
                "pan {panning}, down {down}, zoom {zoom:?}, {cursor:?}"
            );
        }
    }

    #[test]
    fn a_drawn_cursor_keeps_the_arrow_under_it() {
        assert_eq!(
            Shown::Drawn(Glyph::Crosshair).style(),
            CursorStyle::Arrow,
            "GPUI cannot hide the pointer"
        );
        assert_eq!(
            Shown::System(CursorStyle::OpenHand).style(),
            CursorStyle::OpenHand,
            "a system cursor is asked for as it is"
        );
    }

    #[test]
    fn the_ink_tip_is_clamped_to_what_shows() {
        assert_eq!(ink_radius(0.0), MIN_DOT, "a hairline still shows");
        assert_eq!(ink_radius(3.0), 1.5);
        assert_eq!(ink_radius(10.0), 5.0);
        assert_eq!(
            ink_radius(1.0e9),
            MAX_DOT,
            "a wide stroke doesn't cover the view"
        );
        assert_eq!(ink_radius(f64::NAN), MIN_DOT);
        assert_eq!(ink_radius(f64::INFINITY), MIN_DOT);
        let Shown::Drawn(Glyph::Dot { color, radius }) = ink((None, 10.0)) else {
            panic!("ink draws a dot");
        };
        assert_eq!((color, radius), (None, 5.0));
    }

    // --- the geometry ------------------------------------------------------

    #[test]
    fn the_rotate_arc_bulges_through_the_pointer() {
        let at = point(100.0, 100.0);
        let c = rotate_centre(at, 0.0);
        assert!(
            close(c.x, at.x - 11.0) && close(c.y, at.y),
            "the arc's centre is a radius behind the pointer: {c:?}"
        );
        let c = rotate_centre(at, 90.0);
        assert!(
            close(c.x, at.x) && close(c.y, at.y - 11.0),
            "turned with the direction: {c:?}"
        );
        for degrees in [0.0_f32, 45.0, 90.0, -30.0] {
            let curve = rotate_arc(at, degrees);
            assert_eq!(curve.len(), 13, "twelve steps: {degrees}");
            let mid = curve[6];
            assert!(
                close(mid.x, at.x) && close(mid.y, at.y),
                "{degrees}: the arc passes through the pointer, {mid:?}"
            );
            let c = rotate_centre(at, degrees);
            for p in &curve {
                let r = ((p.x - c.x).powi(2) + (p.y - c.y).powi(2)).sqrt();
                assert!(
                    close(r, ROTATE_RADIUS),
                    "{degrees}: every point is on the circle"
                );
            }
            let heads = rotate_heads(at, degrees);
            assert_eq!(heads[0].len(), 3);
            assert_eq!(heads[1].len(), 3);
        }
    }

    #[test]
    fn the_crosshair_opens_at_the_pointer() {
        let at = point(10.0, 20.0);
        let arms = crosshair_arms(at);
        assert_eq!(arms[0], [point(-1.0, 20.0), point(7.0, 20.0)], "left");
        assert_eq!(arms[1], [point(13.0, 20.0), point(21.0, 20.0)], "right");
        assert_eq!(arms[2], [point(10.0, 9.0), point(10.0, 17.0)], "up");
        assert_eq!(arms[3], [point(10.0, 23.0), point(10.0, 31.0)], "down");
    }

    #[test]
    fn the_pen_cross_opens_at_the_pointer() {
        let at = point(0.0, 0.0);
        let cross = pen_cross(at);
        assert_eq!(cross[0], [point(-8.0, 0.0), point(-2.5, 0.0)]);
        assert_eq!(cross[1], [point(2.5, 0.0), point(8.0, 0.0)]);
        assert_eq!(cross[2], [point(0.0, -8.0), point(0.0, -2.5)]);
        assert_eq!(cross[3], [point(0.0, 2.5), point(0.0, 8.0)]);

        assert!(
            pen_mark(at, PenCursor::New).is_empty(),
            "a new point has no mark"
        );
        let b = point(10.0, 10.0);
        let close_ring = pen_mark(at, PenCursor::Close);
        assert_eq!(close_ring.len(), 1);
        assert_eq!(
            close_ring[0].len(),
            14,
            "a full ring plus its closing point"
        );
        for p in &close_ring[0] {
            let r = ((p.x - b.x).powi(2) + (p.y - b.y).powi(2)).sqrt();
            assert!(close(r, 3.0), "the ring is 3 points about the mark");
        }
        let add = pen_mark(at, PenCursor::Add);
        assert_eq!(add.len(), 2, "a plus: two lines");
        assert_eq!(add[0], [point(6.5, 10.0), point(13.5, 10.0)]);
        assert_eq!(add[1], [point(10.0, 6.5), point(10.0, 13.5)]);
        let bend = pen_mark(at, PenCursor::Bend);
        assert_eq!(bend.len(), 1);
        assert!(
            close(bend[0][0].x, 6.5) && close(bend[0][0].y, 6.5),
            "the bend starts above its corner"
        );
        assert!(
            close(bend[0][12].x, 13.5) && close(bend[0][12].y, 13.5),
            "and ends to its right"
        );
        assert_eq!(
            pen_mark(at, PenCursor::Delete),
            vec![vec![point(6.5, 10.0), point(13.5, 10.0)]]
        );
    }

    #[test]
    fn the_handle_arrow_leans_left_of_the_pointer() {
        let at = point(5.0, 7.0);
        assert_eq!(
            handle_arrow(at),
            [at, point(5.0, 20.5), point(14.5, 16.5)],
            "the tip is the hot spot and the body hangs below and right"
        );
    }

    #[test]
    fn the_swatch_sits_down_and_right_of_the_pointer() {
        let at = point(30.0, 40.0);
        assert_eq!(
            swatch_centre(at),
            point(46.0, 56.0),
            "down and right of the pointer"
        );
    }

    #[test]
    fn the_icon_hot_spot_is_at_the_pointers_tip() {
        let at = point(50.0, 60.0);
        let o = icon_origin(at);
        assert_eq!(o, point(47.5, 46.5), "the 16 px box over the pointer");

        let dropper = eyedropper_parts();
        assert_eq!(
            dropper[0].0[0],
            point(2.5, 13.5),
            "the dropper's tip is the hot spot"
        );
        assert_eq!(
            point(o.x + dropper[0].0[0].x, o.y + dropper[0].0[0].y),
            at,
            "so the tip lands on the pointer"
        );
        let comment = comment_parts();
        assert_eq!(
            comment[0].0.last().copied(),
            Some(point(2.5, 13.5)),
            "the pin's tail is the hot spot"
        );
        for (pts, _) in dropper.into_iter().chain(comment) {
            for p in pts {
                assert!(
                    (0.0..=ICON_SIZE).contains(&p.x) && (0.0..=ICON_SIZE).contains(&p.y),
                    "{p:?} is outside the icon's box"
                );
            }
        }
    }

    #[test]
    fn the_capsule_wraps_its_segment() {
        let a = point(10.5, 5.5);
        let b = point(12.0, 4.0);
        let outline = capsule(a, b, 1.6);
        assert!(outline.len() >= 12, "two half rings: {}", outline.len());
        for p in &outline {
            let d = distance_to_segment(*p, a, b);
            assert!(d <= 1.6 + 1e-3, "{p:?} is outside the capsule: {d}");
        }
        assert!(
            outline
                .iter()
                .any(|p| (distance_to_segment(*p, a, b) - 1.6).abs() < 1e-3),
            "the outline is exactly the radius away"
        );
    }

    // --- the layer, in a real window ---------------------------------------

    /// The cursor layer on its own, in a window.
    struct LayerView {
        session: Rc<RefCell<Session>>,
        state: Rc<RefCell<CursorState>>,
    }

    impl Render for LayerView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            // A size of its own, so the layer's bounds are the ones the test says they are.
            div()
                .w(px(WINDOW.0))
                .h(px(WINDOW.1))
                .child(CursorsLayer::new(self.session.clone(), self.state.clone()).element())
        }
    }

    /// The window the layer is drawn in.
    const WINDOW: (f32, f32) = (1200.0, 900.0);

    /// A session on one empty page, with the camera at the page's origin and zoom 1.
    fn session_with_a_page() -> Rc<RefCell<Session>> {
        let doc = Document::new("Project");
        let session = Rc::new(RefCell::new(Session::with_document(doc)));
        {
            let mut session = session.borrow_mut();
            let ds = session.ds_mut().expect("a document");
            ds.view.vw = WINDOW.0 as f64;
            ds.view.vh = WINDOW.1 as f64;
            ds.view.cx = 0.0;
            ds.view.cy = 0.0;
            ds.view.zoom = 1.0;
        }
        session
    }

    /// Draw the layer once, in the test's window.
    fn draw(window: &mut VisualTestContext, view: &Entity<LayerView>) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(WINDOW.0), px(WINDOW.1)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// The layer, drawn in a window of its own.
    fn open_layer(
        cx: &mut TestAppContext,
        session: Rc<RefCell<Session>>,
    ) -> (
        Rc<RefCell<CursorState>>,
        Entity<LayerView>,
        &mut VisualTestContext,
    ) {
        let state = Rc::new(RefCell::new(CursorState::default()));
        let (view, window) = cx.add_window_view({
            let session = session.clone();
            let state = state.clone();
            move |_, _| LayerView {
                session: session.clone(),
                state: state.clone(),
            }
        });
        draw(window, &view);
        (state, view, window)
    }

    #[gpui::test]
    fn the_cursor_layer_draws_the_tools_glyph_in_a_window(cx: &mut TestAppContext) {
        let session = session_with_a_page();
        session.borrow_mut().tool.overlay.cursor = Cursor::Rotate(45.0);
        let (state, view, window) = open_layer(cx, session);
        let bounds = window
            .debug_bounds("cursors-layer")
            .expect("the cursor layer is laid out");
        assert_eq!(
            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            WINDOW,
            "the layer fills the window it is drawn in"
        );
        assert_eq!(
            state.borrow().viewport,
            Viewport::new(bounds),
            "and it knows where the canvas is"
        );
        assert!(
            state.borrow().hitbox.is_some(),
            "the cursor style has a hitbox to sit on"
        );

        window.simulate_mouse_move(
            point(px(600.0), px(450.0)),
            None::<MouseButton>,
            Modifiers::none(),
        );
        draw(window, &view);
        assert_eq!(
            state.borrow().shown,
            Some(Shown::Drawn(Glyph::Rotate(45.0))),
            "the tool's cursor is drawn at the pointer"
        );

        // Panning replaces it: the open hand, closed while a button is down.
        state.borrow_mut().panning = true;
        draw(window, &view);
        assert_eq!(
            state.borrow().shown,
            Some(Shown::System(CursorStyle::OpenHand))
        );
        state.borrow_mut().button_down = true;
        draw(window, &view);
        assert_eq!(
            state.borrow().shown,
            Some(Shown::System(CursorStyle::ClosedHand))
        );
    }

    #[gpui::test]
    fn the_ink_tools_tip_is_the_engines_own(cx: &mut TestAppContext) {
        let session = session_with_a_page();
        {
            let mut session = session.borrow_mut();
            session.tool.tool = ToolId::Marker;
            session.tool.overlay.cursor = Cursor::Ink;
        }
        // At the window's middle, with the camera at the page's origin, the page point is (0, 0).
        let tip = session
            .borrow()
            .ink_tip(Point::new(0.0, 0.0), 1.0)
            .expect("the Marker has an ink tip");
        let (state, view, window) = open_layer(cx, session);
        window.simulate_mouse_move(
            point(px(600.0), px(450.0)),
            None::<MouseButton>,
            Modifiers::none(),
        );
        draw(window, &view);
        assert_eq!(
            state.borrow().shown,
            Some(ink(tip)),
            "the engine's ink sizes the dot, not the fallback"
        );
    }
}
