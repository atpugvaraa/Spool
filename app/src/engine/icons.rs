//! Icons: the editor's icon set and their SVG bodies.
//!
//! Ported 1:1 from figcraft's `ui-egui/src/icons.rs`, glyph for glyph. Every icon is drawn
//! on the same 16×16 grid with the same primitives and the same coordinates as the
//! reference; the primitives emit SVG body markup instead of egui shapes, and [`icon`]
//! wraps that markup in a GPUI SVG element, so a caller asks for an icon by name and a size.
//!
//! Two rendering details cannot survive the move to SVG, and are kept as close as they can
//! be: the reference hints strokes onto the device pixel grid (an SVG does not know the
//! device), so glyphs keep the reference's unhinted coordinates with a one-unit stroke; and
//! the gradient swatches, which the reference paints as vertex-coloured meshes, are stepped
//! opacity bands.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::fmt::Write as _;

use gpui::{px, svg, Hsla, IntoElement, Styled};

/// The grid every glyph is drawn on, in units: the native icon size.
pub const NATIVE_SIZE: f32 = 16.0;

/// A glyph's stroke width, in grid units: one pixel at [`NATIVE_SIZE`].
const STROKE: f32 = 1.0;

/// The number of times each shading triangle is split before it is painted flat: the depth
/// of the stepped fade that stands in for the reference's interpolated mesh.
const SHADE_DEPTH: u32 = 2;

macro_rules! icons {
    ($($(#[$m:meta])* $name:ident,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Icon {
            $($(#[$m])* $name,)*
        }

        impl Icon {
            /// Every icon, in declaration order (the icon gallery, tests).
            pub const ALL: &[Icon] = &[$(Icon::$name,)*];

            /// The icon's name: the variant's own name, unique across the set.
            pub fn name(self) -> &'static str {
                match self {
                    $(Icon::$name => stringify!($name),)*
                }
            }

            /// The icon called `name`, if there is one.
            pub fn from_name(name: &str) -> Option<Icon> {
                match name {
                    $(stringify!($name) => Some(Icon::$name),)*
                    _ => None,
                }
            }
        }
    };
}

icons! {
    Move,
    /// Select layers using a colour: selection corners around a colour swatch.
    SelectColor,
    Scale,
    FitContents,
    Hand,
    Frame,
    Section,
    Slice,
    Rectangle,
    Line,
    Arrow,
    Ellipse,
    Polygon,
    Star,
    Image,
    /// A layer with a video fill: the image mark's frame with a play triangle in it.
    Video,
    Pen,
    Pencil,
    Text,
    TextOnPath,
    Comment,
    Actions,
    Chevron,
    ChevronRight,
    ChevronLeft,
    ChevronUp,
    Plus,
    Minus,
    Eye,
    EyeOff,
    Lock,
    Unlock,
    Component,
    Instance,
    ComponentSet,
    Group,
    Vector,
    Bend,
    PaintBucket,
    Lasso,
    Cut,
    Crop,
    Boolean,
    Page,
    Check,
    Close,
    /// Window buttons: minimise, maximise, restore.
    WinMinimize,
    WinMaximize,
    WinRestore,
    Search,
    Grid,
    AlignLeft,
    AlignHCenter,
    AlignRight,
    AlignTop,
    AlignVCenter,
    AlignBottom,
    DistributeH,
    DistributeV,
    Rotate,
    FlipH,
    FlipV,
    CornerRadius,
    /// A smooth corner with its two tangent endpoints.
    CornerSmoothing,
    /// Individual corners: the rounded corner each field sets.
    CornerTopLeft,
    CornerTopRight,
    CornerBottomRight,
    CornerBottomLeft,
    Angle,
    IndependentCorners,
    /// Individual padding: a frame with one inward tick per side, each set alone.
    IndependentPadding,
    LinkOn,
    LinkOff,
    LayoutH,
    LayoutV,
    LayoutWrap,
    LayoutGrid,
    AutoLayout,
    ClipContent,
    Effects,
    Styles,
    Menu,
    Play,
    /// The right panel's play button: right.rs strokes this triangle (1.4 px) instead of
    /// painting an icon.
    PlayOutline,
    Home,
    Bell,
    Panels,
    Help,
    Dots,
    Mask,
    TextAlignLeft,
    TextAlignCenter,
    TextAlignRight,
    TextAlignJustify,
    TextTop,
    TextMiddle,
    TextBottom,
    Eyedropper,
    Code,
    Assets,
    /// Libraries: an open book.
    Library,
    Layers,
    Opacity,
    Blend,
    Export,
    StrokeIcon,
    Fill,
    /// Gradient kinds: a swatch outline holding a fade of that kind.
    GradientLinear,
    GradientRadial,
    GradientAngular,
    GradientDiamond,
    Sun,
    Moon,
    Undo,
    Redo,
    Union,
    Subtract,
    Intersect,
    Exclude,
    Hug,
    FillContainer,
    Fixed,
    PaddingH,
    PaddingV,
    /// Individual padding sides: a frame with the controlled side filled.
    PaddingTop,
    PaddingRight,
    PaddingBottom,
    PaddingLeft,
    Gap,
    Reset,
    Detach,
    Variable,
    Clock,
    /// A branch of a file: a vertical stem with a second track forking off it.
    Branch,
    Eraser,
    /// Variable width: a stroke swelling in the middle with a width handle above and below.
    VariableWidth,
    /// Shape builder: merge regions (and the tool).
    ShapeBuilder,
    /// Shape builder: remove regions.
    ShapeBuilderRemove,
    Swap,
    Link,
    Prototype,
    /// The prototype preview pane: a small window playing a frame.
    Preview,
    Section2,
    Logo,
    /// Ignore auto layout: a layer pinned at an offset inside its frame.
    AbsolutePosition,
    /// A component slot: a dashed frame with a plus, a place that takes any content.
    Slot,
    /// Edit settings: two sliders.
    Adjust,
    /// Show as a list.
    ViewList,
    /// Show as a grid of swatches.
    ViewGrid,
    /// Add an emoji reaction: a smiling face.
    Reaction,
    /// Drag to reorder: two columns of three dots.
    DragHandle,
    /// Arc start: a circle with a radius to the dot where the arc begins.
    ArcStart,
    /// Arc sweep: a circle with a wedge cut out of it.
    ArcSweep,
    /// Arc ratio: a ring.
    ArcRatio,
    /// A colour outside the screen's gamut: a triangle with an exclamation mark.
    GamutWarning,
    /// Online: a globe (a circle with its equator and a meridian).
    Online,
    /// In a live session others get into: a point sending waves to both sides.
    LiveShared,
    /// Disconnected from a live session: the point and its waves, struck through.
    LiveDisconnected,
    /// A file of yours on a server that only you get into: a point inside a closed ring.
    LivePrivate,
    /// A design file: a pen nib leaning to the left, its grip filled.
    PenNib,
    /// A board file (and the sticky note tool): a note with its bottom corner folded up.
    Board,
    /// Board templates: a board laid out in blocks, a note and lines of text. A table: a grid.
    /// The table bar's rows and columns: a strip with a plus or a minus beyond its end.
    Templates,
    Table,
    AddRow,
    RemoveRow,
    AddColumn,
    RemoveColumn,
    /// Board tools: a chisel-tipped marker; a broad highlighter over its band; a connector
    /// between two boxes; shapes (a square behind a circle); a stamp (a badge with a check).
    Marker,
    Highlighter,
    Connector,
    /// A curved connector: the connector's two boxes joined by a quarter bend instead of a corner.
    CurvedConnector,
    Shapes,
    Stamp,
    /// Washi tape: a slanted strip with zigzag (torn) ends and stripes across it.
    Tape,
    /// A mind map: a first node with two branches curving out to two lines of text.
    MindMap,
    /// Running a board session: a stopwatch (the timer), two bars (pause) and a ballot going
    /// into a box (voting).
    Timer,
    Pause,
    Vote,
    /// The timer's music: a speaker with two sound waves, and the same speaker crossed out
    /// (muted).
    Sound,
    SoundOff,
    /// A measurement: a dimension line with arrowheads between two end ticks.
    Measure,
    /// The Annotation tool: a note with two lines of text, its leader running down to the dot
    /// pinned on a layer.
    Annotate,
    /// A box with an arrow leaving it at the top right (open in a window of its own), and with
    /// one coming back into it (return it).
    PopOut,
    PopIn,
    /// A folder of the project library: a box with a tab at its top left.
    Folder,
    /// A new folder: the folder with a plus inside.
    FolderPlus,
    /// A favourite: a solid five-pointed star.
    StarFilled,
}

impl Icon {
    /// The icon's body markup: its glyph on the 16-unit grid, painted in `currentColor`.
    ///
    /// The match in `draw` is exhaustive over the enum, so every variant has a glyph and a
    /// new variant cannot be added without one.
    pub fn svg_body(self) -> String {
        let mut out = String::new();
        let mut p = P { out: &mut out };
        draw(&mut p, self);
        out
    }

    /// The icon's complete SVG document, sized to the 16-unit grid.
    pub fn svg_document(self) -> String {
        let mut out = String::from(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">"#,
        );
        out.push_str(&self.svg_body());
        out.push_str("</svg>");
        out
    }
}

/// The GPUI element for `icon`: a `size`-square glyph tinted `color`.
pub fn icon(icon: Icon, size: f32, color: Hsla) -> impl IntoElement {
    let document = icon.svg_document();
    svg()
        .data(document.as_bytes())
        .text_color(color)
        .w(px(size))
        .h(px(size))
}

/// Points along a circular arc from angle `a0` to `a1` (radians, y down: increasing is clockwise).
fn arc_pts(cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> impl Iterator<Item = (f32, f32)> {
    let n = ((a1 - a0).abs() * r * 1.5).ceil().clamp(6.0, 48.0) as usize;
    (0..=n).map(move |i| {
        let t = a0 + (a1 - a0) * i as f32 / n as f32;
        (cx + r * t.cos(), cy + r * t.sin())
    })
}

/// A capsule (stadium) outline from `a` to `b` with radius `r`.
fn capsule(a: (f32, f32), b: (f32, f32), r: f32) -> Vec<(f32, f32)> {
    let th = (b.1 - a.1).atan2(b.0 - a.0);
    arc_pts(b.0, b.1, r, th - FRAC_PI_2, th + FRAC_PI_2)
        .chain(arc_pts(a.0, a.1, r, th + FRAC_PI_2, th + 3.0 * FRAC_PI_2))
        .collect()
}

/// An SVG path's `d` for a polyline through `pts`.
fn polyline(pts: &[(f32, f32)], closed: bool) -> String {
    if pts.is_empty() {
        return String::new();
    }
    let mut d = String::new();
    for (i, &(x, y)) in pts.iter().enumerate() {
        let _ = if i == 0 {
            write!(d, "M{x} {y}")
        } else {
            write!(d, "L{x} {y}")
        };
    }
    if closed {
        d.push('Z');
    }
    d
}

/// The midpoint of two shaded vertices, its alpha averaged.
fn mid(a: (f32, f32, f32), b: (f32, f32, f32)) -> (f32, f32, f32) {
    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0, (a.2 + b.2) / 2.0)
}

/// The glyph writer: the reference's `P` painter, emitting SVG body markup on the 16-unit
/// grid instead of egui shapes. The grid is the viewBox, so grid units are SVG units.
struct P<'a> {
    out: &'a mut String,
}

impl P<'_> {
    fn raw(&self, x: f32, y: f32) -> (f32, f32) {
        (x, y)
    }

    /// A hinted stroke vertex: the SVG keeps the reference's coordinates as they are.
    fn sp(&self, x: f32, y: f32) -> (f32, f32) {
        self.raw(x, y)
    }

    /// A straight stroke.
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.stroke(&[(x0, y0), (x1, y1)], false, STROKE);
    }

    /// A polyline of straight segments.
    fn poly(&mut self, pts: &[(f32, f32)], closed: bool) {
        self.stroke(pts, closed, STROKE);
    }

    /// A path with curves (arcs, capsules).
    fn path(&mut self, pts: &[(f32, f32)], closed: bool) {
        self.stroke(pts, closed, STROKE);
    }

    /// An open or closed stroke of `width` grid units.
    fn stroke(&mut self, pts: &[(f32, f32)], closed: bool, width: f32) {
        if pts.len() < 2 {
            return;
        }
        let d = polyline(pts, closed);
        let _ = write!(
            self.out,
            r#"<path d="{d}" fill="none" stroke="currentColor" stroke-width="{width}" stroke-linecap="butt" stroke-linejoin="round"/>"#
        );
    }

    /// A filled polygon, convex or not.
    fn fill(&mut self, pts: &[(f32, f32)]) {
        if pts.len() < 3 {
            return;
        }
        let d = polyline(pts, true);
        let _ = write!(self.out, r#"<path d="{d}" fill="currentColor"/>"#);
    }

    /// A polygon filled in the icon colour at reduced alpha, so the strokes over it stay readable.
    fn fill_soft(&mut self, pts: &[(f32, f32)]) {
        if pts.len() < 3 {
            return;
        }
        let d = polyline(pts, true);
        let _ = write!(
            self.out,
            r#"<path d="{d}" fill="currentColor" fill-opacity="0.4"/>"#
        );
    }

    /// A shaded triangle mesh: each triangle is split and painted in flat steps, since SVG
    /// has no vertex-coloured mesh.
    fn shade(&mut self, verts: &[(f32, f32, f32)], tris: &[u32]) {
        for t in tris.chunks_exact(3) {
            self.shade_tri(
                verts[t[0] as usize],
                verts[t[1] as usize],
                verts[t[2] as usize],
                SHADE_DEPTH,
            );
        }
    }

    fn shade_tri(
        &mut self,
        a: (f32, f32, f32),
        b: (f32, f32, f32),
        c: (f32, f32, f32),
        depth: u32,
    ) {
        if depth == 0 {
            let alpha = (a.2 + b.2 + c.2) / 3.0;
            if alpha <= 0.0 {
                return;
            }
            let _ = write!(
                self.out,
                r#"<path d="M{} {}L{} {}L{} {}Z" fill="currentColor" fill-opacity="{alpha}"/>"#,
                a.0, a.1, b.0, b.1, c.0, c.1
            );
            return;
        }
        let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
        self.shade_tri(a, ab, ca, depth - 1);
        self.shade_tri(ab, b, bc, depth - 1);
        self.shade_tri(ca, bc, c, depth - 1);
        self.shade_tri(ab, bc, ca, depth - 1);
    }

    /// A disc of radius `r` at the centre, as a fan from the top, clockwise: each slice's rim
    /// alphas from `rim` and its centre's from `centre`, both of how far round it is (0..1).
    fn shade_fan(&mut self, r: f32, centre: impl Fn(f32) -> f32, rim: impl Fn(f32) -> f32) {
        const SLICES: u32 = 32;
        let at = |t: f32| {
            let a = -FRAC_PI_2 + t * TAU;
            (8.0 + r * a.cos(), 8.0 + r * a.sin())
        };
        let mut verts = Vec::new();
        for i in 0..SLICES {
            let (t0, t1) = (i as f32 / SLICES as f32, (i + 1) as f32 / SLICES as f32);
            let ((x0, y0), (x1, y1)) = (at(t0), at(t1));
            verts.extend([
                (8.0, 8.0, centre((t0 + t1) / 2.0)),
                (x0, y0, rim(t0)),
                (x1, y1, rim(t1)),
            ]);
        }
        let tris: Vec<u32> = (0..SLICES * 3).collect();
        self.shade(&verts, &tris);
    }

    fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
        let _ = write!(
            self.out,
            r#"<rect x="{x0}" y="{y0}" width="{}" height="{}" rx="{r}" fill="none" stroke="currentColor" stroke-width="{STROKE}"/>"#,
            x1 - x0,
            y1 - y0
        );
    }

    fn fill_rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
        let _ = write!(
            self.out,
            r#"<rect x="{x0}" y="{y0}" width="{}" height="{}" rx="{r}" fill="currentColor"/>"#,
            x1 - x0,
            y1 - y0
        );
    }

    fn circle(&mut self, x: f32, y: f32, r: f32) {
        let _ = write!(
            self.out,
            r#"<circle cx="{x}" cy="{y}" r="{r}" fill="none" stroke="currentColor" stroke-width="{STROKE}"/>"#
        );
    }

    fn dot(&mut self, x: f32, y: f32, r: f32) {
        let _ = write!(
            self.out,
            r#"<circle cx="{x}" cy="{y}" r="{r}" fill="currentColor"/>"#
        );
    }

    fn arc(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
        self.path(&arc_pts(cx, cy, r, a0, a1).collect::<Vec<_>>(), false);
    }

    /// An open arrowhead at `tip` pointing along angle `dir`, arms `len` long.
    fn head(&mut self, tip: (f32, f32), dir: f32, len: f32) {
        let arm = |a: f32| (tip.0 + len * a.cos(), tip.1 + len * a.sin());
        self.path(
            &[arm(dir + PI - FRAC_PI_4), tip, arm(dir + PI + FRAC_PI_4)],
            false,
        );
    }

    /// An arc with an arrowhead at its end, pointing the way it runs.
    fn arc_arrow(&mut self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
        self.arc(cx, cy, r, a0, a1);
        let tip = (cx + r * a1.cos(), cy + r * a1.sin());
        let dir = a1 + if a1 > a0 { FRAC_PI_2 } else { -FRAC_PI_2 };
        self.head(tip, dir, 2.6);
    }

    /// A rounded corner mark: an L at (`x`, `y`) opening towards (`dx`, `dy`), `len` long.
    fn corner(&mut self, x: f32, y: f32, dx: f32, dy: f32, len: f32, r: f32) {
        let a0 = 0.0f32.atan2(-dx);
        let mut a1 = (-dy).atan2(0.0);
        if a1 - a0 > PI {
            a1 -= TAU;
        } else if a0 - a1 > PI {
            a1 += TAU;
        }
        let mut c = vec![(x, y + len * dy)];
        c.extend(arc_pts(x + r * dx, y + r * dy, r, a0, a1));
        c.push((x + len * dx, y));
        self.path(&c, false);
    }

    /// Short dashes along the outline of a box (`n` per side).
    fn dashed_box(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, n: usize) {
        let seg = |a: f32, b: f32, i: usize| {
            let step = (b - a) / (2 * n - 1) as f32;
            (a + 2.0 * i as f32 * step, a + (2 * i + 1) as f32 * step)
        };
        for i in 0..n {
            let (a, b) = seg(x0 - 0.5, x1 + 0.5, i);
            self.line(a, y0, b, y0);
            self.line(a, y1, b, y1);
            let (a, b) = seg(y0 - 0.5, y1 + 0.5, i);
            self.line(x0, a, x0, b);
            self.line(x1, a, x1, b);
        }
    }
}

/// An open hand: four fingers (the middle one tallest), then the palm and the thumb.
fn hand(p: &mut P) {
    for (x, top) in [(4.5, 5.0), (6.5, 3.5), (8.5, 4.0), (10.5, 5.5)] {
        let mut f = vec![(x, 8.0)];
        f.extend(arc_pts(x + 1.0, top, 1.0, PI, TAU));
        f.push((x + 2.0, 8.0));
        p.path(&f, false);
    }
    let mut h = vec![(12.5, 8.0), (12.5, 10.0)];
    h.extend(arc_pts(9.5, 10.0, 3.0, 0.0, FRAC_PI_2));
    h.extend([(8.0, 13.0), (3.0, 9.4)]);
    h.extend(arc_pts(3.6, 8.6, 1.0, 2.2, 5.3));
    h.push((4.5, 8.5));
    p.path(&h, false);
}

/// A curve with a smooth point and its handle line.
fn bend(p: &mut P) {
    let pts: Vec<(f32, f32)> = (0..=16)
        .map(|i| {
            let t = i as f32 / 16.0;
            let u = 1.0 - t;
            (
                u * u * 2.5 + 2.0 * u * t * 8.0 + t * t * 13.5,
                u * u * 13.5 + 2.0 * u * t * 1.5 + t * t * 13.5,
            )
        })
        .collect();
    p.path(&pts, false);
    p.line(3.0, 7.5, 13.0, 7.5);
    p.dot(3.0, 7.5, 1.3);
    p.dot(13.0, 7.5, 1.3);
    p.fill_rect(7.0, 6.0, 9.0, 9.0, 0.0);
}

/// A five-pointed star, stroked.
fn star(p: &mut P) {
    let pts: Vec<(f32, f32)> = (0..10)
        .map(|i| {
            let a = -FRAC_PI_2 + PI * i as f32 / 5.0;
            let r = if i % 2 == 0 { 6.0 } else { 2.7 };
            (8.0 + r * a.cos(), 8.6 + r * a.sin())
        })
        .collect();
    p.path(&pts, true);
}

/// The Component icon.
fn draw_component(p: &mut P) {
    for (cx, cy) in [(8.0, 4.2), (11.8, 8.0), (8.0, 11.8), (4.2, 8.0)] {
        p.fill(&[
            (cx, cy - 2.5),
            (cx + 2.5, cy),
            (cx, cy + 2.5),
            (cx - 2.5, cy),
        ]);
    }
}

/// The ComponentSet icon.
fn draw_componentset(p: &mut P) {
    for (cx, cy) in [(8.0, 4.3), (11.7, 8.0), (8.0, 11.7), (4.3, 8.0)] {
        p.path(
            &[
                (cx, cy - 2.2),
                (cx + 2.2, cy),
                (cx, cy + 2.2),
                (cx - 2.2, cy),
            ],
            true,
        );
    }
}

/// The Group icon.
fn draw_group(p: &mut P) {
    for (x, y, dx, dy) in [
        (2.5, 2.5, 1.0, 1.0),
        (13.5, 2.5, -1.0, 1.0),
        (2.5, 13.5, 1.0, -1.0),
        (13.5, 13.5, -1.0, -1.0),
    ] {
        p.poly(&[(x + 3.5 * dx, y), (x, y), (x, y + 3.5 * dy)], false);
    }
}

/// The Grid/LayoutGrid icons.
fn draw_grid_layoutgrid(p: &mut P) {
    for i in [2.5, 6.5, 10.5] {
        for j in [2.5, 6.5, 10.5] {
            p.rect(i, j, i + 3.0, j + 3.0, 0.0);
        }
    }
}

/// The FlipH icon.
fn draw_fliph(p: &mut P) {
    for y in [1.0, 5.0, 9.0, 13.0] {
        p.line(7.5, y, 7.5, y + 2.0);
    }
    p.poly(&[(5.5, 3.5), (5.5, 12.5), (1.5, 12.5)], true);
    p.fill(&[(9.0, 3.0), (14.0, 13.0), (9.0, 13.0)]);
}

/// A speaker with two sound waves (`on`), or crossed out.
fn speaker(p: &mut P, on: bool) {
    p.poly(
        &[
            (2.5, 6.0),
            (5.0, 6.0),
            (8.5, 3.0),
            (8.5, 13.0),
            (5.0, 10.0),
            (2.5, 10.0),
        ],
        true,
    );
    if on {
        p.arc(8.5, 8.0, 3.0, -FRAC_PI_4, FRAC_PI_4);
        p.arc(8.5, 8.0, 5.5, -FRAC_PI_4, FRAC_PI_4);
    } else {
        p.line(10.5, 6.0, 14.0, 10.0);
        p.line(14.0, 6.0, 10.5, 10.0);
    }
}

/// Draw `icon` on the 16-unit grid through `p`.
fn draw(p: &mut P, icon: Icon) {
    use Icon::*;
    match icon {
        Move => p.fill(&[
            (4.0, 2.0),
            (4.0, 13.6),
            (6.9, 10.9),
            (8.8, 14.8),
            (10.6, 14.0),
            (8.7, 10.2),
            (12.6, 10.2),
        ]),
        SelectColor => {
            p.poly(&[(2.5, 5.5), (2.5, 2.5), (5.5, 2.5)], false);
            p.poly(&[(10.5, 2.5), (13.5, 2.5), (13.5, 5.5)], false);
            p.poly(&[(2.5, 10.5), (2.5, 13.5), (5.5, 13.5)], false);
            p.poly(&[(10.5, 13.5), (13.5, 13.5), (13.5, 10.5)], false);
            p.circle(8.0, 8.0, 2.5);
        }
        Scale => {
            p.rect(2.5, 7.5, 8.5, 13.5, 0.0);
            p.line(6.0, 10.0, 13.0, 3.0);
            p.poly(&[(9.5, 2.5), (13.5, 2.5), (13.5, 6.5)], false);
        }
        FitContents => {
            // Four frame corners around the content: a compact mark for fitting the frame.
            p.poly(&[(2.5, 6.0), (2.5, 2.5), (6.0, 2.5)], false);
            p.poly(&[(10.0, 2.5), (13.5, 2.5), (13.5, 6.0)], false);
            p.poly(&[(2.5, 10.0), (2.5, 13.5), (6.0, 13.5)], false);
            p.poly(&[(10.0, 13.5), (13.5, 13.5), (13.5, 10.0)], false);
            p.rect(5.5, 5.5, 10.5, 10.5, 0.0);
        }
        Hand => {
            hand(p);
        }
        Frame => {
            // Inset a unit from the box: four long strokes read heavier than the outlines
            // beside them at full size (#737).
            p.line(5.5, 3.0, 5.5, 13.0);
            p.line(10.5, 3.0, 10.5, 13.0);
            p.line(3.0, 5.5, 13.0, 5.5);
            p.line(3.0, 10.5, 13.0, 10.5);
        }
        Section | Section2 => {
            p.rect(2.5, 5.5, 13.5, 13.5, 1.0);
            p.fill_rect(2.0, 2.0, 9.0, 6.0, 1.0);
        }
        Slice => {
            // A knife, one silhouette (#739): a slim blade to the top right, outlined like the
            // rest of the row, and a solid handle whose end overlaps the blade's base so the two
            // join at every size.
            p.poly(&[(13.5, 2.5), (5.0, 8.0), (8.0, 11.0)], true);
            p.fill(&capsule((2.8, 13.2), (5.9, 10.1), 1.3));
        }
        Bend => {
            bend(p);
        }
        PaintBucket => {
            p.poly(&[(2.5, 8.0), (7.5, 3.0), (12.5, 8.0), (7.5, 13.0)], true);
            p.fill(&[(2.5, 8.0), (12.5, 8.0), (7.5, 13.0)]);
            p.line(7.5, 3.0, 5.0, 0.5);
            p.dot(13.5, 11.5, 1.5);
        }
        Lasso => {
            p.path(
                &arc_pts(8.5, 6.5, 5.0, 0.0, TAU)
                    .map(|(x, y)| (x, 6.5 + (y - 6.5) * 0.7))
                    .collect::<Vec<_>>(),
                true,
            );
            p.path(&[(5.0, 9.3), (4.5, 11.5), (6.0, 12.5), (4.5, 14.5)], false);
        }
        Cut => {
            p.circle(4.5, 11.5, 2.0);
            p.circle(11.5, 11.5, 2.0);
            p.line(6.0, 10.0, 11.5, 2.5);
            p.line(10.0, 10.0, 4.5, 2.5);
        }
        Crop => {
            // Two right angles overlapping into a frame, each running past the other's corner.
            p.poly(&[(4.5, 1.5), (4.5, 11.5), (14.5, 11.5)], false);
            p.poly(&[(1.5, 4.5), (11.5, 4.5), (11.5, 14.5)], false);
        }
        Rectangle => p.rect(2.5, 2.5, 13.5, 13.5, 1.0),
        Line => p.line(2.5, 13.5, 13.5, 2.5),
        Arrow => {
            p.line(2.5, 13.5, 13.0, 3.0);
            p.poly(&[(7.5, 2.5), (13.5, 2.5), (13.5, 8.5)], false);
        }
        Ellipse => p.circle(8.0, 8.0, 5.5),
        Polygon => p.poly(&[(8.0, 2.5), (13.5, 12.5), (2.5, 12.5)], true),
        Star => star(p),
        Image => {
            p.rect(2.5, 3.5, 13.5, 12.5, 1.0);
            p.poly(
                &[
                    (2.5, 11.5),
                    (6.0, 8.0),
                    (9.0, 11.0),
                    (10.5, 9.5),
                    (13.5, 12.5),
                ],
                false,
            );
            p.dot(10.5, 6.5, 1.1);
        }
        Video => {
            p.rect(2.5, 3.5, 13.5, 12.5, 1.0);
            p.fill(&[(6.5, 5.5), (10.5, 8.0), (6.5, 10.5)]);
        }
        Pen => {
            p.poly(
                &[
                    (8.0, 2.0),
                    (12.5, 8.5),
                    (10.5, 13.5),
                    (5.5, 13.5),
                    (3.5, 8.5),
                ],
                true,
            );
            p.line(8.0, 2.0, 8.0, 7.0);
            p.dot(8.0, 8.8, 1.2);
        }
        Pencil => {
            p.poly(
                &[
                    (2.5, 13.5),
                    (3.2, 10.3),
                    (10.5, 3.0),
                    (13.0, 5.5),
                    (5.7, 12.8),
                ],
                true,
            );
            p.line(9.0, 4.5, 11.5, 7.0);
        }
        Text => {
            // Inset like the Frame mark, so its long strokes don't outweigh the outlines (#737).
            p.line(3.0, 3.5, 12.0, 3.5);
            p.line(7.5, 3.0, 7.5, 12.5);
            p.line(3.5, 3.0, 3.5, 5.5);
            p.line(11.5, 3.0, 11.5, 5.5);
            p.line(5.5, 12.5, 9.5, 12.5);
        }
        TextOnPath => {
            // A small T above the curve it follows.
            p.line(4.5, 3.0, 11.5, 3.0);
            p.line(8.0, 3.0, 8.0, 8.5);
            p.poly(
                &[
                    (2.0, 13.5),
                    (5.0, 11.5),
                    (8.0, 10.8),
                    (11.0, 11.5),
                    (14.0, 13.5),
                ],
                false,
            );
        }
        Comment => {
            let mut b: Vec<(f32, f32)> = arc_pts(8.5, 7.5, 5.0, 2.75, TAU + 1.95).collect();
            b.push((2.5, 13.5));
            p.path(&b, true);
        }
        Actions => p.poly(
            &[
                (9.0, 2.0),
                (3.5, 9.0),
                (7.5, 9.0),
                (6.5, 14.0),
                (12.5, 7.0),
                (8.5, 7.0),
            ],
            true,
        ),
        Chevron => p.poly(&[(4.5, 6.0), (8.0, 9.5), (11.5, 6.0)], false),
        ChevronUp => p.poly(&[(4.5, 10.0), (8.0, 6.5), (11.5, 10.0)], false),
        ChevronRight => p.poly(&[(6.0, 4.5), (9.5, 8.0), (6.0, 11.5)], false),
        ChevronLeft => p.poly(&[(10.0, 4.5), (6.5, 8.0), (10.0, 11.5)], false),
        Plus | Minus => {
            // Every arm is the same length from the shared centre.
            let c = p.sp(8.0, 8.0);
            let half = STROKE / 2.0;
            let reach = 5.0 + half;
            p.fill_rect(c.0 - reach, c.1 - half, c.0 + reach, c.1 + half, 0.0);
            if icon == Plus {
                p.fill_rect(c.0 - half, c.1 - reach, c.0 + half, c.1 - half, 0.0);
                p.fill_rect(c.0 - half, c.1 + half, c.0 + half, c.1 + reach, 0.0);
            }
        }
        Eye | EyeOff => {
            // An almond (two arcs meeting at the corners) with the pupil.
            let (r, cy, half) = (7.0f32, 7.5f32, 5.5f32);
            let a = (half / r).asin();
            let d = r * a.cos();
            let mut e: Vec<(f32, f32)> =
                arc_pts(8.0, cy + d, r, -FRAC_PI_2 - a, -FRAC_PI_2 + a).collect();
            e.extend(arc_pts(8.0, cy - d, r, FRAC_PI_2 - a, FRAC_PI_2 + a));
            p.path(&e, true);
            if icon == Eye {
                p.circle(8.0, cy, 2.0);
            } else {
                p.line(3.0, 13.0, 13.0, 2.0);
            }
        }
        Lock | Unlock => {
            p.rect(3.5, 7.5, 12.5, 13.5, 1.0);
            p.dot(8.0, 10.5, 1.0);
            if icon == Lock {
                p.line(5.5, 7.5, 5.5, 5.5);
                p.line(10.5, 7.5, 10.5, 5.5);
                p.arc(8.0, 5.5, 2.5, PI, TAU);
            } else {
                p.line(10.5, 7.5, 10.5, 4.5);
                p.arc(13.0, 4.5, 2.5, PI, TAU);
            }
        }
        Component => draw_component(p),
        ComponentSet => draw_componentset(p),
        Instance => p.path(&[(8.0, 2.0), (14.0, 8.0), (8.0, 14.0), (2.0, 8.0)], true),
        Group => draw_group(p),
        Vector => {
            p.path(&[(3.0, 12.5), (6.0, 4.0), (10.0, 12.0), (13.0, 3.5)], false);
            p.fill_rect(1.5, 11.0, 4.5, 14.0, 0.0);
            p.fill_rect(11.5, 2.0, 14.5, 5.0, 0.0);
        }
        Boolean | Union => {
            // Two squares offset diagonally: the outline of both together, filled.
            let both = [
                (2.5, 2.5),
                (9.5, 2.5),
                (9.5, 6.5),
                (13.5, 6.5),
                (13.5, 13.5),
                (6.5, 13.5),
                (6.5, 9.5),
                (2.5, 9.5),
            ];
            p.fill_soft(&both);
            p.poly(&both, true);
        }
        Subtract => {
            // The first square less the overlap, filled; both squares outlined.
            p.fill_soft(&[
                (2.5, 2.5),
                (9.5, 2.5),
                (9.5, 6.5),
                (6.5, 6.5),
                (6.5, 9.5),
                (2.5, 9.5),
            ]);
            p.rect(2.5, 2.5, 9.5, 9.5, 0.0);
            p.rect(6.5, 6.5, 13.5, 13.5, 0.0);
        }
        Intersect => {
            // Only the overlap filled; both squares outlined.
            p.fill_soft(&[(6.5, 6.5), (9.5, 6.5), (9.5, 9.5), (6.5, 9.5)]);
            p.rect(2.5, 2.5, 9.5, 9.5, 0.0);
            p.rect(6.5, 6.5, 13.5, 13.5, 0.0);
        }
        Exclude => {
            // Both squares less the overlap, filled; both squares outlined.
            p.fill_soft(&[
                (2.5, 2.5),
                (9.5, 2.5),
                (9.5, 6.5),
                (6.5, 6.5),
                (6.5, 9.5),
                (2.5, 9.5),
            ]);
            p.fill_soft(&[
                (13.5, 6.5),
                (13.5, 13.5),
                (6.5, 13.5),
                (6.5, 9.5),
                (9.5, 9.5),
                (9.5, 6.5),
            ]);
            p.rect(2.5, 2.5, 9.5, 9.5, 0.0);
            p.rect(6.5, 6.5, 13.5, 13.5, 0.0);
        }
        Page => {
            p.poly(
                &[
                    (3.5, 2.5),
                    (9.5, 2.5),
                    (12.5, 5.5),
                    (12.5, 13.5),
                    (3.5, 13.5),
                ],
                true,
            );
            p.poly(&[(9.5, 2.5), (9.5, 5.5), (12.5, 5.5)], false);
        }
        Check => p.poly(&[(3.0, 8.5), (6.5, 12.0), (13.0, 4.5)], false),
        Close => {
            p.line(4.0, 4.0, 12.0, 12.0);
            p.line(12.0, 4.0, 4.0, 12.0);
        }
        WinMinimize => p.line(3.0, 8.5, 13.0, 8.5),
        WinMaximize => p.rect(3.5, 3.5, 12.5, 12.5, 0.0),
        WinRestore => {
            // A window in front of another.
            p.rect(3.5, 5.5, 10.5, 12.5, 0.0);
            p.poly(
                &[
                    (5.5, 5.5),
                    (5.5, 3.5),
                    (12.5, 3.5),
                    (12.5, 10.5),
                    (10.5, 10.5),
                ],
                false,
            );
        }
        Search => {
            p.circle(7.0, 7.0, 4.5);
            p.line(10.5, 10.5, 14.0, 14.0);
        }
        Grid | LayoutGrid => draw_grid_layoutgrid(p),
        AlignLeft => {
            p.line(2.5, 2.0, 2.5, 14.0);
            p.fill_rect(4.0, 4.0, 13.0, 7.0, 0.0);
            p.fill_rect(4.0, 9.0, 9.0, 12.0, 0.0);
        }
        AlignHCenter => {
            p.line(7.5, 2.0, 7.5, 14.0);
            p.fill_rect(2.0, 4.0, 13.0, 7.0, 0.0);
            p.fill_rect(4.0, 9.0, 11.0, 12.0, 0.0);
        }
        AlignRight => {
            p.line(13.5, 2.0, 13.5, 14.0);
            p.fill_rect(3.0, 4.0, 12.0, 7.0, 0.0);
            p.fill_rect(7.0, 9.0, 12.0, 12.0, 0.0);
        }
        AlignTop => {
            p.line(2.0, 2.5, 14.0, 2.5);
            p.fill_rect(4.0, 4.0, 7.0, 13.0, 0.0);
            p.fill_rect(9.0, 4.0, 12.0, 9.0, 0.0);
        }
        AlignVCenter => {
            p.line(2.0, 7.5, 14.0, 7.5);
            p.fill_rect(4.0, 2.0, 7.0, 13.0, 0.0);
            p.fill_rect(9.0, 4.0, 12.0, 11.0, 0.0);
        }
        AlignBottom => {
            p.line(2.0, 13.5, 14.0, 13.5);
            p.fill_rect(4.0, 3.0, 7.0, 12.0, 0.0);
            p.fill_rect(9.0, 7.0, 12.0, 12.0, 0.0);
        }
        DistributeH | Gap => {
            p.line(2.5, 2.0, 2.5, 14.0);
            p.line(13.5, 2.0, 13.5, 14.0);
            p.fill_rect(6.0, 4.0, 10.0, 12.0, 0.0);
        }
        DistributeV => {
            p.line(2.0, 2.5, 14.0, 2.5);
            p.line(2.0, 13.5, 14.0, 13.5);
            p.fill_rect(4.0, 6.0, 12.0, 10.0, 0.0);
        }
        Rotate => p.arc_arrow(8.0, 8.5, 5.0, -PI * 0.55, PI * 1.25),
        Reset => p.arc_arrow(8.0, 8.5, 5.0, -PI * 0.45, -PI * 2.25),
        FlipH => draw_fliph(p),
        FlipV => {
            for x in [1.0, 5.0, 9.0, 13.0] {
                p.line(x, 7.5, x + 2.0, 7.5);
            }
            p.poly(&[(3.5, 5.5), (12.5, 5.5), (12.5, 1.5)], true);
            p.fill(&[(3.0, 9.0), (13.0, 9.0), (13.0, 14.0)]);
        }
        CornerRadius | CornerTopLeft => p.corner(2.5, 2.5, 1.0, 1.0, 11.5, 6.0),
        CornerSmoothing => {
            // An original superellipse corner, with dots marking its tangent endpoints.
            let points: Vec<_> = (0..=24)
                .map(|i| {
                    let a = i as f32 / 24.0 * FRAC_PI_2;
                    (
                        2.5 + 11.0 * (1.0 - a.cos().max(0.0).sqrt()),
                        2.5 + 11.0 * (1.0 - a.sin().max(0.0).sqrt()),
                    )
                })
                .collect();
            p.path(&points, false);
            p.dot(2.5, 13.5, 1.0);
            p.dot(13.5, 2.5, 1.0);
        }
        CornerTopRight => p.corner(13.5, 2.5, -1.0, 1.0, 11.5, 6.0),
        CornerBottomRight => p.corner(13.5, 13.5, -1.0, -1.0, 11.5, 6.0),
        CornerBottomLeft => p.corner(2.5, 13.5, 1.0, -1.0, 11.5, 6.0),
        Angle => {
            // Two rays from a vertex, the arc between them marking the angle.
            p.path(&[(13.5, 13.0), (2.5, 13.0), (10.5, 3.0)], false);
            p.path(
                &arc_pts(2.5, 13.0, 6.0, (-10.0f32).atan2(8.0), 0.0).collect::<Vec<_>>(),
                false,
            );
        }
        IndependentCorners => {
            for (x, y, dx, dy) in [
                (2.5, 2.5, 1.0, 1.0),
                (13.5, 2.5, -1.0, 1.0),
                (2.5, 13.5, 1.0, -1.0),
                (13.5, 13.5, -1.0, -1.0),
            ] {
                p.corner(x, y, dx, dy, 4.0, 2.0);
            }
        }
        IndependentPadding => {
            // A frame outline with one inward tick per side: each side's padding, set alone.
            p.rect(2.5, 2.5, 13.5, 13.5, 2.0);
            p.line(8.0, 2.5, 8.0, 5.0);
            p.line(13.5, 8.0, 11.0, 8.0);
            p.line(8.0, 13.5, 8.0, 11.0);
            p.line(2.5, 8.0, 5.0, 8.0);
        }
        LinkOn | Link => {
            p.path(&capsule((4.0, 12.0), (6.5, 9.5), 2.4), true);
            p.path(&capsule((9.5, 6.5), (12.0, 4.0), 2.4), true);
            p.line(6.2, 9.8, 9.8, 6.2);
        }
        LinkOff => {
            p.path(&capsule((3.5, 12.5), (5.5, 10.5), 2.2), true);
            p.path(&capsule((10.5, 5.5), (12.5, 3.5), 2.2), true);
            p.line(9.5, 12.0, 9.5, 14.0);
            p.line(12.0, 9.5, 14.0, 9.5);
            p.line(2.0, 6.5, 4.0, 6.5);
            p.line(6.5, 2.0, 6.5, 4.0);
        }
        LayoutH => {
            p.fill_rect(2.0, 3.0, 7.0, 13.0, 1.0);
            p.fill_rect(9.0, 3.0, 14.0, 13.0, 1.0);
        }
        LayoutV => {
            p.fill_rect(3.0, 2.0, 13.0, 7.0, 1.0);
            p.fill_rect(3.0, 9.0, 13.0, 14.0, 1.0);
        }
        LayoutWrap => {
            let mut w = vec![(2.0, 4.5), (10.5, 4.5)];
            w.extend(arc_pts(10.5, 7.5, 3.0, -FRAC_PI_2, FRAC_PI_2));
            w.push((4.0, 10.5));
            p.path(&w, false);
            p.head((3.5, 10.5), PI, 2.8);
        }
        AutoLayout => {
            p.rect(2.5, 2.5, 13.5, 13.5, 2.0);
            p.fill_rect(5.0, 5.0, 7.0, 11.0, 0.0);
            p.fill_rect(9.0, 5.0, 11.0, 11.0, 0.0);
        }
        ClipContent => {
            p.rect(4.5, 4.5, 13.5, 13.5, 0.0);
            p.line(2.5, 1.0, 2.5, 11.0);
            p.line(1.0, 2.5, 11.0, 2.5);
        }
        Effects | Sun => {
            p.circle(8.0, 8.0, if icon == Sun { 2.5 } else { 3.0 });
            for i in 0..8 {
                let a = i as f32 * FRAC_PI_4;
                let (r0, r1) = if i % 2 == 0 { (4.8, 6.6) } else { (4.6, 5.8) };
                p.line(
                    8.0 + r0 * a.cos(),
                    8.0 + r0 * a.sin(),
                    8.0 + r1 * a.cos(),
                    8.0 + r1 * a.sin(),
                );
            }
        }
        Styles => {
            for (x, y) in [(5.0, 5.0), (11.0, 5.0), (5.0, 11.0), (11.0, 11.0)] {
                p.dot(x, y, 2.2);
            }
        }
        Menu => {
            for y in [3.5, 7.5, 11.5] {
                p.line(2.0, y, 14.0, y);
            }
        }
        Play => p.fill(&[(4.5, 2.5), (13.5, 8.0), (4.5, 13.5)]),
        PlayOutline => p.stroke(&[(3.0, 1.0), (15.0, 8.0), (3.0, 15.0)], true, 1.4),
        Home => {
            // The roof's peak stays centred; the floor stops at the door.
            p.path(
                &[
                    (6.5, 13.5),
                    (3.5, 13.5),
                    (3.5, 7.0),
                    (8.0, 2.8),
                    (12.5, 7.0),
                    (12.5, 13.5),
                    (9.5, 13.5),
                ],
                false,
            );
            p.poly(&[(6.5, 13.5), (6.5, 9.5), (9.5, 9.5), (9.5, 13.5)], false);
        }
        Bell => {
            let mut b = vec![(2.5, 11.5), (4.0, 10.0), (4.0, 7.0)];
            b.extend(arc_pts(8.0, 7.0, 4.0, PI, TAU));
            b.extend([(12.0, 10.0), (13.5, 11.5)]);
            p.path(&b, true);
            p.arc(8.0, 12.0, 1.8, 0.0, PI);
        }
        Panels => {
            p.rect(2.5, 3.5, 13.5, 12.5, 1.0);
            p.line(5.5, 4.0, 5.5, 12.0);
            p.line(10.5, 4.0, 10.5, 12.0);
        }
        Help => {
            p.circle(8.0, 8.0, 6.0);
            p.arc(8.0, 6.4, 2.0, PI * 1.05, TAU + 0.7);
            p.path(&[(9.5, 7.7), (8.0, 8.8), (8.0, 9.8)], false);
            p.dot(8.0, 11.6, 0.9);
        }
        Dots => {
            for x in [3.5, 8.0, 12.5] {
                p.dot(x, 8.0, 1.25);
            }
        }
        Mask | Opacity => {
            p.circle(8.0, 8.0, 5.5);
            let side = if icon == Mask { -FRAC_PI_2 } else { FRAC_PI_2 };
            p.fill(&arc_pts(8.0, 8.0, 5.5, side, side + PI).collect::<Vec<_>>());
        }
        TextAlignLeft => {
            for (y, x1) in [(3.5, 14.0), (6.5, 10.0), (9.5, 14.0), (12.5, 9.0)] {
                p.line(2.0, y, x1, y);
            }
        }
        TextAlignCenter => {
            for (y, h) in [(3.5, 6.0), (6.5, 4.0), (9.5, 6.0), (12.5, 3.0)] {
                p.line(8.0 - h, y, 8.0 + h, y);
            }
        }
        TextAlignRight => {
            for (y, x0) in [(3.5, 2.0), (6.5, 6.0), (9.5, 2.0), (12.5, 7.0)] {
                p.line(x0, y, 14.0, y);
            }
        }
        TextAlignJustify => {
            for y in [3.5, 6.5, 9.5, 12.5] {
                p.line(2.0, y, 14.0, y);
            }
        }
        TextTop => {
            p.line(2.0, 2.5, 14.0, 2.5);
            p.line(7.5, 5.0, 7.5, 14.0);
            p.head((7.5, 5.0), -FRAC_PI_2, 3.2);
        }
        TextMiddle => {
            p.line(2.0, 7.5, 14.0, 7.5);
            p.line(7.5, 1.0, 7.5, 5.0);
            p.head((7.5, 5.0), FRAC_PI_2, 2.6);
            p.line(7.5, 10.0, 7.5, 14.0);
            p.head((7.5, 10.0), -FRAC_PI_2, 2.6);
        }
        TextBottom => {
            p.line(2.0, 13.5, 14.0, 13.5);
            p.line(7.5, 2.0, 7.5, 11.0);
            p.head((7.5, 11.0), FRAC_PI_2, 3.2);
        }
        Eyedropper => {
            p.poly(
                &[
                    (2.5, 13.5),
                    (3.0, 11.0),
                    (8.5, 5.5),
                    (10.5, 7.5),
                    (5.0, 13.0),
                ],
                true,
            );
            p.path(&capsule((10.5, 5.5), (12.0, 4.0), 1.6), true);
            p.line(7.5, 4.5, 11.5, 8.5);
        }
        Code => {
            p.poly(&[(5.5, 4.0), (2.0, 8.0), (5.5, 12.0)], false);
            p.poly(&[(10.5, 4.0), (14.0, 8.0), (10.5, 12.0)], false);
            p.line(9.0, 3.0, 7.0, 13.0);
        }
        Assets => {
            p.path(&[(5.0, 2.0), (8.0, 5.0), (5.0, 8.0), (2.0, 5.0)], true);
            p.circle(11.0, 5.0, 2.5);
            p.rect(2.5, 9.5, 7.5, 13.5, 0.0);
            p.poly(&[(11.0, 9.0), (13.5, 13.5), (8.5, 13.5)], true);
        }
        Library => {
            p.poly(
                &[
                    (7.5, 4.5),
                    (5.5, 3.5),
                    (1.5, 3.5),
                    (1.5, 12.5),
                    (5.5, 12.5),
                    (7.5, 13.5),
                ],
                false,
            );
            p.poly(
                &[
                    (8.5, 4.5),
                    (10.5, 3.5),
                    (14.5, 3.5),
                    (14.5, 12.5),
                    (10.5, 12.5),
                    (8.5, 13.5),
                ],
                false,
            );
            p.line(7.5, 4.5, 7.5, 13.5);
            p.line(8.5, 4.5, 8.5, 13.5);
        }
        Layers => {
            p.poly(&[(8.0, 2.5), (14.0, 5.5), (8.0, 8.5), (2.0, 5.5)], true);
            p.poly(&[(2.0, 8.0), (8.0, 11.0), (14.0, 8.0)], false);
            p.poly(&[(2.0, 10.5), (8.0, 13.5), (14.0, 10.5)], false);
        }
        Blend => {
            p.circle(6.0, 8.0, 4.0);
            p.circle(10.0, 8.0, 4.0);
        }
        Export => {
            p.line(7.5, 2.0, 7.5, 10.0);
            p.head((7.5, 2.0), -FRAC_PI_2, 3.5);
            p.poly(&[(2.5, 8.5), (2.5, 13.5), (12.5, 13.5), (12.5, 8.5)], false);
        }
        StrokeIcon => p.rect(2.5, 2.5, 13.5, 13.5, 2.0),
        Fill => p.fill_rect(2.0, 2.0, 14.0, 14.0, 2.0),
        GradientLinear => {
            p.rect(2.5, 2.5, 13.5, 13.5, 2.0);
            p.shade(
                &[
                    (4.0, 4.0, 1.0),
                    (12.0, 4.0, 0.0),
                    (12.0, 12.0, 0.0),
                    (4.0, 12.0, 1.0),
                ],
                &[0, 1, 2, 0, 2, 3],
            );
        }
        GradientRadial => {
            p.rect(2.5, 2.5, 13.5, 13.5, 2.0);
            p.shade_fan(5.5, |_| 1.0, |_| 0.0);
        }
        GradientAngular => {
            // Once round from the top: the seam shows where the sweep starts.
            p.rect(2.5, 2.5, 13.5, 13.5, 2.0);
            p.shade_fan(4.0, |t| 1.0 - t, |t| 1.0 - t);
        }
        GradientDiamond => {
            p.rect(2.5, 2.5, 13.5, 13.5, 2.0);
            let v = [
                (8.0, 8.0, 1.0),
                (8.0, 2.5, 0.0),
                (13.5, 8.0, 0.0),
                (8.0, 13.5, 0.0),
                (2.5, 8.0, 0.0),
            ];
            p.shade(&v, &[0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 1]);
        }
        Moon => {
            // A crescent: the outer rim, then the shadowing circle's edge back.
            let mut m: Vec<(f32, f32)> =
                arc_pts(8.0, 8.0, 5.5, 0.166 + 0.12, TAU - 1.737 - 0.12).collect();
            m.extend(arc_pts(11.0, 5.0, 4.6, -2.586 - 0.18, 1.016 - TAU + 0.18));
            p.path(&m, true);
        }
        Undo | Redo => {
            // A U-turn arrow: back along the top, round, and out along the bottom.
            let undo = icon == Undo;
            let f = |x: f32| if undo { x } else { 16.0 - x };
            let mut u = vec![(f(3.0), 5.5), (f(9.5), 5.5)];
            let a1 = if undo { FRAC_PI_2 } else { -3.0 * FRAC_PI_2 };
            u.extend(arc_pts(f(9.5), 9.0, 3.5, -FRAC_PI_2, a1));
            u.push((f(6.0), 12.5));
            p.path(&u, false);
            p.head((f(3.0), 5.5), if undo { PI } else { 0.0 }, 3.0);
        }
        Hug => {
            p.poly(&[(2.5, 4.5), (5.5, 7.5), (2.5, 10.5)], false);
            p.poly(&[(13.5, 4.5), (10.5, 7.5), (13.5, 10.5)], false);
            p.line(6.0, 7.5, 10.0, 7.5);
        }
        FillContainer => {
            p.poly(&[(5.0, 4.5), (2.0, 7.5), (5.0, 10.5)], false);
            p.poly(&[(11.0, 4.5), (14.0, 7.5), (11.0, 10.5)], false);
            p.line(2.0, 7.5, 14.0, 7.5);
        }
        Fixed => {
            p.line(2.5, 4.0, 2.5, 11.0);
            p.line(13.5, 4.0, 13.5, 11.0);
            p.line(3.0, 7.5, 13.0, 7.5);
        }
        PaddingH => {
            // Horizontal padding: bars down the padded left and right sides in their frame.
            p.rect(2.5, 2.5, 13.5, 13.5, 1.0);
            p.fill_rect(2.5, 2.5, 5.5, 13.5, 1.0);
            p.fill_rect(10.5, 2.5, 13.5, 13.5, 1.0);
        }
        PaddingV => {
            // Vertical padding: bars across the padded top and bottom in their frame.
            p.rect(2.5, 2.5, 13.5, 13.5, 1.0);
            p.fill_rect(2.5, 2.5, 13.5, 5.5, 1.0);
            p.fill_rect(2.5, 10.5, 13.5, 13.5, 1.0);
        }
        PaddingTop => {
            p.rect(2.5, 2.5, 13.5, 13.5, 1.0);
            p.fill_rect(2.5, 2.5, 13.5, 5.5, 1.0);
        }
        PaddingRight => {
            p.rect(2.5, 2.5, 13.5, 13.5, 1.0);
            p.fill_rect(10.5, 2.5, 13.5, 13.5, 1.0);
        }
        PaddingBottom => {
            p.rect(2.5, 2.5, 13.5, 13.5, 1.0);
            p.fill_rect(2.5, 10.5, 13.5, 13.5, 1.0);
        }
        PaddingLeft => {
            p.rect(2.5, 2.5, 13.5, 13.5, 1.0);
            p.fill_rect(2.5, 2.5, 5.5, 13.5, 1.0);
        }
        Online => {
            p.circle(8.0, 8.0, 5.5);
            p.line(2.5, 8.0, 13.5, 8.0);
            let meridian: Vec<(f32, f32)> = arc_pts(0.0, 0.0, 1.0, 0.0, TAU)
                .map(|(x, y)| (8.0 + 2.4 * x, 8.0 + 5.5 * y))
                .collect();
            p.path(&meridian, true);
        }
        LiveShared => {
            p.dot(8.0, 8.0, 1.6);
            for r in [3.6, 6.0] {
                p.arc(8.0, 8.0, r, -FRAC_PI_4, FRAC_PI_4);
                p.arc(8.0, 8.0, r, PI - FRAC_PI_4, PI + FRAC_PI_4);
            }
        }
        LiveDisconnected => {
            p.dot(8.0, 8.0, 1.6);
            for r in [3.6, 6.0] {
                p.arc(8.0, 8.0, r, -FRAC_PI_4, FRAC_PI_4);
                p.arc(8.0, 8.0, r, PI - FRAC_PI_4, PI + FRAC_PI_4);
            }
            p.line(3.0, 13.0, 13.0, 3.0);
        }
        LivePrivate => {
            p.dot(8.0, 8.0, 1.6);
            p.circle(8.0, 8.0, 5.0);
        }
        Clock => {
            p.circle(7.5, 7.5, 5.5);
            p.line(7.5, 4.0, 7.5, 8.0);
            p.line(7.5, 7.5, 10.0, 10.0);
        }
        ShapeBuilder | ShapeBuilderRemove => {
            // Two overlapping rings; their shared lens filled (merge) or crossed out (remove).
            let (r, d) = (4.5f32, 2.0f32);
            let a = (d / r).acos();
            p.circle(8.0 - d, 8.0, r);
            p.circle(8.0 + d, 8.0, r);
            if icon == ShapeBuilder {
                let lens: Vec<(f32, f32)> = arc_pts(8.0 - d, 8.0, r, -a, a)
                    .chain(arc_pts(8.0 + d, 8.0, r, PI - a, PI + a))
                    .collect();
                p.fill(&lens);
            } else {
                p.line(6.2, 9.8, 9.8, 6.2);
            }
        }
        Eraser => {
            // A tilted block with a band near its tip, over a short trace line.
            p.poly(
                &[
                    (2.5, 10.0),
                    (9.5, 3.0),
                    (13.5, 7.0),
                    (7.0, 13.5),
                    (6.0, 13.5),
                ],
                true,
            );
            p.line(5.5, 7.0, 9.5, 11.0);
            p.line(7.0, 13.5, 14.0, 13.5);
        }
        VariableWidth => {
            // A lens-shaped stroke, thin at both ends, and a width handle on either side.
            let edge = |i: i32, side: f32| {
                let f = i as f32 / 12.0;
                (2.0 + 11.0 * f, 7.5 + side * 3.0 * (PI * f).sin())
            };
            let lens: Vec<(f32, f32)> = (0..=12)
                .map(|i| edge(i, -1.0))
                .chain((0..=12).rev().map(|i| edge(i, 1.0)))
                .collect();
            p.fill(&lens);
            p.line(7.5, 2.0, 7.5, 13.0);
            p.dot(7.5, 2.0, 1.5);
            p.dot(7.5, 13.0, 1.5);
        }
        Variable => {
            // A hexagon with a dot: an original mark for "bind a value".
            let pts: Vec<(f32, f32)> = (0..6)
                .map(|i| {
                    let a = std::f32::consts::FRAC_PI_3 * i as f32 + std::f32::consts::FRAC_PI_6;
                    (8.0 + 6.0 * a.cos(), 8.0 + 6.0 * a.sin())
                })
                .collect();
            p.path(&pts, true);
            p.dot(8.0, 8.0, 1.7);
        }
        Detach => {
            p.path(&[(8.0, 2.0), (14.0, 8.0), (8.0, 14.0), (2.0, 8.0)], true);
            p.line(3.0, 13.0, 13.0, 3.0);
        }
        Swap => {
            p.line(2.0, 4.5, 13.0, 4.5);
            p.head((13.0, 4.5), 0.0, 2.8);
            p.line(3.0, 11.5, 14.0, 11.5);
            p.head((3.0, 11.5), PI, 2.8);
        }
        Prototype => {
            p.circle(4.5, 11.5, 2.0);
            p.line(6.0, 10.0, 13.0, 3.0);
            p.poly(&[(8.5, 2.5), (13.5, 2.5), (13.5, 7.5)], false);
        }
        Preview => {
            // A window with a title strip and a play triangle in it.
            p.rect(2.5, 2.5, 13.5, 13.5, 1.0);
            p.line(3.0, 5.5, 13.0, 5.5);
            p.fill(&[(6.5, 7.5), (10.5, 10.0), (6.5, 12.5)]);
        }
        AbsolutePosition => {
            // The frame, a small layer near its top-right corner, and the two offsets pinning it.
            p.rect(2.5, 2.5, 13.5, 13.5, 1.0);
            p.fill_rect(6.0, 6.0, 10.0, 10.0, 0.0);
            p.line(10.0, 7.5, 13.0, 7.5);
            p.line(7.5, 3.0, 7.5, 6.0);
        }
        Slot => {
            p.dashed_box(2.5, 2.5, 12.5, 12.5, 3);
            p.line(7.5, 5.0, 7.5, 10.0);
            p.line(5.0, 7.5, 10.0, 7.5);
        }
        Adjust => {
            p.line(2.0, 4.5, 14.0, 4.5);
            p.line(2.0, 11.5, 14.0, 11.5);
            p.dot(10.5, 4.5, 2.2);
            p.dot(5.5, 11.5, 2.2);
        }
        ViewList => {
            for y in [2.0, 6.0, 10.0] {
                p.fill_rect(2.0, y, 5.0, y + 3.0, 0.0);
                p.line(7.0, y + 1.5, 14.0, y + 1.5);
            }
        }
        Reaction => {
            p.circle(8.0, 8.0, 5.5);
            p.dot(6.0, 6.5, 0.9);
            p.dot(10.0, 6.5, 0.9);
            p.arc(8.0, 8.5, 3.0, 0.6, PI - 0.6);
        }
        DragHandle => {
            for y in [4.0, 8.0, 12.0] {
                p.dot(6.0, y, 1.1);
                p.dot(10.0, y, 1.1);
            }
        }
        ViewGrid => {
            for (x, y) in [(2.5, 2.5), (9.5, 2.5), (2.5, 9.5), (9.5, 9.5)] {
                p.rect(x, y, x + 4.0, y + 4.0, 1.0);
            }
        }
        ArcStart => {
            p.circle(8.0, 8.0, 5.5);
            p.line(8.0, 8.0, 13.5, 8.0);
            p.dot(13.5, 8.0, 1.6);
        }
        ArcSweep => {
            let mut wedge = vec![(8.0, 8.0)];
            wedge.extend(arc_pts(8.0, 8.0, 5.5, 0.0, 1.5 * PI));
            p.path(&wedge, true);
        }
        ArcRatio => {
            p.circle(8.0, 8.0, 5.5);
            p.circle(8.0, 8.0, 2.5);
        }
        GamutWarning => {
            p.poly(&[(8.0, 2.0), (14.5, 13.5), (1.5, 13.5)], true);
            p.line(8.0, 6.0, 8.0, 9.5);
            p.dot(8.0, 11.5, 0.9);
        }
        PenNib => {
            // Drawn pointing down, then leant 35° to the left about the middle.
            let (sin, cos) = (0.61f32, 0.79f32);
            let at = |x: f32, y: f32| (8.0 + x * cos - y * sin, 8.0 + x * sin + y * cos);
            let nib: Vec<(f32, f32)> = [
                (0.0, 6.5),
                (3.4, 1.0),
                (2.4, -2.5),
                (-2.4, -2.5),
                (-3.4, 1.0),
            ]
            .iter()
            .map(|&(x, y)| at(x, y))
            .collect();
            p.path(&nib, true);
            let (a, b) = (at(0.0, 6.5), at(0.0, 2.0));
            p.path(&[a, b], false);
            let (dx, dy) = at(0.0, 0.6);
            p.dot(dx, dy, 1.0);
            let grip: Vec<(f32, f32)> = [(-2.4, -3.4), (2.4, -3.4), (2.4, -5.6), (-2.4, -5.6)]
                .iter()
                .map(|&(x, y)| at(x, y))
                .collect();
            p.fill(&grip);
        }
        Board => {
            p.poly(
                &[
                    (2.5, 2.5),
                    (13.5, 2.5),
                    (13.5, 9.5),
                    (9.5, 13.5),
                    (2.5, 13.5),
                ],
                true,
            );
            p.fill(&[(9.5, 13.5), (9.5, 9.5), (13.5, 9.5)]);
            p.line(5.0, 6.5, 11.0, 6.5);
            p.line(5.0, 9.5, 8.0, 9.5);
        }
        Templates => {
            p.rect(1.5, 2.5, 14.5, 13.5, 1.5);
            p.fill_rect(3.5, 4.5, 7.5, 8.5, 0.5);
            p.line(9.5, 5.5, 12.5, 5.5);
            p.line(9.5, 7.5, 12.5, 7.5);
            p.line(3.5, 11.0, 12.5, 11.0);
        }
        Table => {
            p.rect(1.5, 2.5, 14.5, 13.5, 1.0);
            p.line(1.5, 6.5, 14.5, 6.5);
            p.line(1.5, 10.0, 14.5, 10.0);
            p.line(6.0, 2.5, 6.0, 13.5);
            p.line(10.0, 2.5, 10.0, 13.5);
        }
        AddRow | RemoveRow => {
            p.rect(1.5, 2.5, 14.5, 8.5, 1.0);
            p.line(8.0, 2.5, 8.0, 8.5);
            p.line(5.5, 12.5, 10.5, 12.5);
            if icon == AddRow {
                p.line(8.0, 10.0, 8.0, 15.0);
            }
        }
        AddColumn | RemoveColumn => {
            p.rect(2.5, 1.5, 8.5, 14.5, 1.0);
            p.line(2.5, 8.0, 8.5, 8.0);
            p.line(10.0, 8.0, 15.0, 8.0);
            if icon == AddColumn {
                p.line(12.5, 5.5, 12.5, 10.5);
            }
        }
        Marker => {
            p.poly(
                &[
                    (3.0, 13.0),
                    (3.0, 10.5),
                    (10.0, 3.5),
                    (12.5, 6.0),
                    (5.5, 13.0),
                ],
                true,
            );
            p.line(8.5, 5.0, 11.0, 7.5);
            p.fill(&[(2.0, 14.0), (2.0, 11.5), (4.5, 14.0)]);
        }
        Highlighter => {
            p.poly(&[(4.0, 10.0), (10.5, 3.5), (13.5, 6.5), (7.0, 13.0)], true);
            p.poly(&[(4.0, 10.0), (2.5, 12.5), (4.5, 12.5), (7.0, 13.0)], false);
            p.fill_rect(1.0, 14.0, 15.0, 15.5, 0.0);
        }
        Connector => {
            p.rect(1.5, 1.5, 6.5, 6.5, 1.0);
            p.rect(9.5, 9.5, 14.5, 14.5, 1.0);
            p.poly(&[(6.5, 4.0), (12.0, 4.0), (12.0, 9.0)], false);
            p.head((12.0, 9.0), FRAC_PI_2, 2.4);
        }
        CurvedConnector => {
            p.rect(1.5, 1.5, 6.5, 6.5, 1.0);
            p.rect(9.5, 9.5, 14.5, 14.5, 1.0);
            p.arc(6.5, 9.0, 5.5, -FRAC_PI_2, 0.0);
            p.head((12.0, 9.0), FRAC_PI_2, 2.4);
        }
        Shapes => {
            p.rect(1.5, 5.5, 9.5, 13.5, 1.0);
            p.circle(10.5, 5.5, 4.0);
        }
        Tape => {
            p.poly(
                &[
                    (1.0, 10.0),
                    (10.0, 1.0),
                    (11.5, 3.5),
                    (13.0, 2.5),
                    (15.0, 6.0),
                    (6.0, 15.0),
                    (4.5, 12.5),
                    (3.0, 13.5),
                ],
                true,
            );
            p.line(5.5, 9.5, 8.5, 12.5);
            p.line(8.5, 6.5, 11.5, 9.5);
        }
        Stamp => {
            p.circle(8.0, 8.0, 6.0);
            p.poly(&[(5.0, 8.3), (7.2, 10.5), (11.0, 6.0)], false);
        }
        MindMap => {
            // One outlined idea on the left branching into three outlined ideas on the right.
            p.rect(1.5, 6.0, 5.5, 10.0, 1.0);
            p.line(5.5, 8.0, 10.5, 8.0);
            for (y, ty) in [(1.5, 3.0), (11.5, 13.0)] {
                p.rect(10.5, y, 14.5, y + 3.0, 1.0);
                let curve: Vec<(f32, f32)> = (0..=10)
                    .map(|i| {
                        let t = i as f32 / 10.0;
                        let u = 1.0 - t;
                        let x = u * u * u * 5.5
                            + 3.0 * u * u * t * 8.0
                            + 3.0 * u * t * t * 8.0
                            + t * t * t * 10.5;
                        let y = u * u * u * 8.0
                            + 3.0 * u * u * t * 8.0
                            + 3.0 * u * t * t * ty
                            + t * t * t * ty;
                        (x, y)
                    })
                    .collect();
                p.path(&curve, false);
            }
            p.rect(10.5, 6.5, 14.5, 9.5, 1.0);
        }
        Timer => {
            p.circle(8.0, 9.0, 5.5);
            p.line(8.0, 9.0, 8.0, 6.0);
            p.line(6.0, 1.5, 10.0, 1.5);
            p.line(8.0, 1.5, 8.0, 3.5);
            p.line(12.0, 4.0, 13.5, 2.5);
        }
        Pause => {
            p.fill_rect(4.0, 3.0, 6.5, 13.0, 0.5);
            p.fill_rect(9.5, 3.0, 12.0, 13.0, 0.5);
        }
        Sound => speaker(p, true),
        SoundOff => speaker(p, false),
        Vote => {
            p.rect(2.5, 8.5, 13.5, 13.5, 1.0);
            p.poly(&[(5.5, 8.5), (5.5, 2.5), (10.5, 2.5), (10.5, 8.5)], false);
            p.poly(&[(6.6, 5.6), (7.7, 6.7), (9.4, 4.6)], false);
        }
        PopOut | PopIn => {
            p.poly(
                &[
                    (7.0, 2.5),
                    (2.5, 2.5),
                    (2.5, 13.5),
                    (13.5, 13.5),
                    (13.5, 9.0),
                ],
                false,
            );
            p.line(7.5, 8.5, 13.5, 2.5);
            if icon == PopOut {
                p.poly(&[(9.5, 2.5), (13.5, 2.5), (13.5, 6.5)], false);
            } else {
                p.poly(&[(7.5, 4.5), (7.5, 8.5), (11.5, 8.5)], false);
            }
        }
        Folder => {
            p.poly(
                &[
                    (1.5, 3.5),
                    (6.0, 3.5),
                    (7.5, 5.0),
                    (14.5, 5.0),
                    (14.5, 12.5),
                    (1.5, 12.5),
                ],
                true,
            );
            p.line(1.5, 6.5, 14.5, 6.5);
        }
        FolderPlus => {
            p.poly(
                &[
                    (1.5, 3.5),
                    (6.0, 3.5),
                    (7.5, 5.0),
                    (14.5, 5.0),
                    (14.5, 12.5),
                    (1.5, 12.5),
                ],
                true,
            );
            p.line(8.0, 7.0, 8.0, 11.0);
            p.line(6.0, 9.0, 10.0, 9.0);
        }
        StarFilled => {
            let pts: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let a = -FRAC_PI_2 + PI * i as f32 / 5.0;
                    let r = if i % 2 == 0 { 6.5 } else { 2.9 };
                    (8.0 + r * a.cos(), 8.6 + r * a.sin())
                })
                .collect();
            p.fill(&pts);
        }
        Measure => {
            p.line(2.5, 4.0, 2.5, 12.0);
            p.line(13.5, 4.0, 13.5, 12.0);
            p.line(3.0, 8.0, 13.0, 8.0);
            p.poly(&[(5.5, 5.5), (3.0, 8.0), (5.5, 10.5)], false);
            p.poly(&[(10.5, 5.5), (13.0, 8.0), (10.5, 10.5)], false);
        }
        Annotate => {
            p.rect(6.5, 2.5, 13.5, 9.5, 1.0);
            p.line(8.5, 5.0, 11.5, 5.0);
            p.line(8.5, 7.0, 10.5, 7.0);
            p.line(6.5, 9.5, 4.0, 12.0);
            p.dot(3.5, 12.5, 1.5);
        }
        Branch => {
            p.circle(4.5, 3.8, 1.7);
            p.circle(4.5, 12.2, 1.7);
            p.circle(11.5, 5.2, 1.7);
            p.line(4.5, 5.5, 4.5, 10.5);
            let curve: Vec<(f32, f32)> = (0..=10)
                .map(|i| {
                    let t = i as f32 / 10.0;
                    let u = 1.0 - t;
                    let x = u * u * u * 11.5
                        + 3.0 * u * u * t * 11.5
                        + 3.0 * u * t * t * 4.5
                        + t * t * t * 4.5;
                    let y = u * u * u * 6.9
                        + 3.0 * u * u * t * 9.8
                        + 3.0 * u * t * t * 8.2
                        + t * t * t * 10.5;
                    (x, y)
                })
                .collect();
            p.path(&curve, false);
        }
        Logo => {
            // FigCraft's own mark: the curled tail of the chameleon on the app icon. One bold
            // stroke: a shaft along the bottom, then three half turns, each tighter than the last.
            let mut tail = vec![(13.75, 13.0)];
            tail.extend(arc_pts(7.25, 8.0, 5.0, FRAC_PI_2, 3.0 * FRAC_PI_2));
            tail.extend(arc_pts(7.25, 6.5, 3.5, 3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2));
            tail.extend(arc_pts(7.25, 8.25, 1.75, FRAC_PI_2, 3.0 * FRAC_PI_2));
            p.stroke(&tail, false, 1.7);
            p.dot(13.75, 13.0, 0.85);
            p.dot(7.25, 6.5, 0.85);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every icon draws something, and its body is a fragment of the SVG document.
    #[test]
    fn every_icon_has_body_data() {
        for &icon in Icon::ALL {
            let body = icon.svg_body();
            assert!(!body.trim().is_empty(), "{icon:?} has body data");
            assert!(
                body.contains("<path") || body.contains("<rect") || body.contains("<circle"),
                "{icon:?} draws at least one element: {body}"
            );
            let document = icon.svg_document();
            assert!(
                document.starts_with("<svg") && document.ends_with("</svg>"),
                "{icon:?} is a document"
            );
            assert!(document.contains(&body), "{icon:?} embeds its body");
        }
    }

    /// Names are unique and round-trip through `from_name`.
    #[test]
    fn names_round_trip() {
        let mut seen = std::collections::HashSet::new();
        for &icon in Icon::ALL {
            assert!(seen.insert(icon.name()), "{} is unique", icon.name());
            assert_eq!(Icon::from_name(icon.name()), Some(icon));
        }
        assert_eq!(seen.len(), Icon::ALL.len());
        assert_eq!(Icon::from_name("NotAnIcon"), None);
    }

    /// One drawn icon's element builds.
    #[test]
    fn a_drawn_icon_builds_an_element() {
        let _element = icon(Icon::Move, NATIVE_SIZE, gpui::hsla(0.0, 0.0, 0.0, 1.0)).into_element();
    }
}
