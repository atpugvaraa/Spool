//! Drag sprites: the ghost of what a drag is carrying, drawn under the pointer.
//!
//! Ported from figcraft's `ui-egui/src/canvas/drag_sprite.rs`, which is the
//! specification: while a gesture only translates layers, the canvas shows the
//! dragged content at the place the drag has put it, rather than waiting for
//! the next render of the document. The reference renders the dragged layers
//! into a texture of their own and draws that over the canvas image; this port
//! draws a simplified vector ghost instead, an outline of each dragged root
//! with its size label, because the layers' own pixels are the renderer's job
//! and a ghost is what the canvas can draw without a second render.
//!
//! # Which drags show one
//!
//! The engine already answers that: [`Interaction::moved_by`] is set exactly
//! while the gesture has only moved the selected layers, each by the same
//! offset from the document the gesture started from. It is `None` for a copy
//! made with Alt, for a layer placed by an auto layout flow, for a resize or a
//! rotation, and it is gone with the gesture. [`DragSprite::of`] shows a sprite
//! for exactly those drags.
//!
//! The reference's plan also declines the sprite for render-fidelity reasons:
//! blended or masked layers, backdrop effects, a section on a dark interface,
//! rounded or rotated clipping frames, a view in outline or pixel-preview mode,
//! and a sprite too large for a texture. None of those apply to a vector ghost,
//! which reads nothing under it, has no colours of its own to get wrong and
//! allocates no texture, so they are deliberately not ported here.
//!
//! # What is not here
//!
//! The reference keeps the sprite after the release until the image of the
//! document without the skip is on screen, and re-renders a backdrop effect as
//! it moves. Both belong to the render pipeline's lag; this ghost ends with the
//! gesture, like the engine's `moved_by` does.
//!
//! [`Interaction::moved_by`]: figcraft_engine::Interaction::moved_by

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::{DocState, Session, ViewState};
use figcraft_geom::Rect;
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, Edges, FontWeight, Hsla,
    InteractiveElement, IntoElement, PaintQuad, ParentElement, Pixels, Point as GPoint, ShapedLine,
    SharedString, Styled, TextAlign, TextRun, Window,
};

use super::{page_to_screen, size_label, Viewport};
use crate::theme;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The width of a dragged root's own outline, in logical pixels.
const ROOT_PX: f32 = 1.0;

/// The width of the ghost's whole-bounds outline, in logical pixels.
const GHOST_PX: f32 = 1.5;

/// The opacity of the ghost's fill.
const FILL_ALPHA: f32 = 0.08;

/// Space between the ghost's corner and its label, in logical pixels.
const GAP: f32 = 4.0;

/// Padding inside the label's pill.
const PAD: GPoint<f32> = point(4.0, 2.0);

/// The size of the label's text, in points.
const LABEL_PT: f32 = 10.0;

/// The label's line box, as a multiple of the point size.
const LABEL_LINE: f32 = 1.2;

/// The corner radius of the label's pill.
const PILL_RADIUS: f32 = 3.0;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// The ghost of what a drag is carrying, in page coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct DragSprite {
    /// The dragged roots' page-space bounds in the document the gesture
    /// started from, as `(x0, y0, x1, y1)`.
    pub bounds: [f64; 4],
    /// Each dragged root's page-space bounds there, in paint order.
    pub outlines: Vec<[f64; 4]>,
    /// How far the drag has moved them so far, in page units.
    pub delta: (f64, f64),
    /// The size of what is dragged, as the canvas labels a box.
    pub label: String,
}

impl DragSprite {
    /// The ghost for the drag `ds` is in, if it is one a ghost can stand in
    /// for: a translation-only move of a non-empty selection.
    pub fn of(ds: &DocState) -> Option<Self> {
        let interaction = ds.interaction.as_ref()?;
        let delta = interaction.moved_by?;
        if !(delta.0.is_finite() && delta.1.is_finite()) {
            return None;
        }
        let doc = interaction.doc.as_ref();
        // A selected layer inside another selected one is drawn by its
        // ancestor: the reference takes the roots the same way.
        let selected: HashSet<NodeId> = interaction.selection.iter().copied().collect();
        let roots: Vec<NodeId> = interaction
            .selection
            .iter()
            .copied()
            .filter(|id| {
                doc.node(*id).is_some() && !doc.ancestors(*id).iter().any(|a| selected.contains(a))
            })
            .collect();
        let bounds = doc.bounds_of(&roots)?;
        if !(bounds.width().is_finite() && bounds.height().is_finite()) {
            return None;
        }
        let outlines = roots
            .iter()
            .filter_map(|id| doc.world_bounds(*id))
            .map(rect4)
            .collect();
        let line = match roots.as_slice() {
            [id] => doc
                .node(*id)
                .is_some_and(|n| matches!(n.kind, NodeKind::Line)),
            _ => false,
        };
        Some(Self {
            bounds: rect4(bounds),
            outlines,
            delta,
            label: size_label(bounds.width(), bounds.height(), line),
        })
    }

    /// The ghost's page rectangle now: [`Self::bounds`] moved by
    /// [`Self::delta`], as `(x0, y0, x1, y1)`.
    pub fn rect(&self) -> [f64; 4] {
        let [x0, y0, x1, y1] = self.bounds;
        let (dx, dy) = self.delta;
        [x0 + dx, y0 + dy, x1 + dx, y1 + dy]
    }

    /// The ghost's top-left corner on the page, where the drag has put it.
    pub fn origin(&self) -> (f64, f64) {
        let [x0, y0, _, _] = self.rect();
        (x0, y0)
    }

    /// The size of what is dragged, in page units.
    pub fn size(&self) -> (f64, f64) {
        let [x0, y0, x1, y1] = self.bounds;
        (x1 - x0, y1 - y0)
    }

    /// Each dragged root's outline now, moved by the drag.
    pub fn outline_rects(&self) -> Vec<[f64; 4]> {
        let (dx, dy) = self.delta;
        self.outlines
            .iter()
            .map(|[x0, y0, x1, y1]| [x0 + dx, y0 + dy, x1 + dx, y1 + dy])
            .collect()
    }
}

/// A page rectangle as the `(x0, y0, x1, y1)` array the canvas speaks.
fn rect4(r: Rect) -> [f64; 4] {
    [r.x0, r.y0, r.x1, r.y1]
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// The ghost's colour: the canvas's selection accent.
fn accent() -> Hsla {
    Hsla::from(rgb(theme::ACCENT))
}

/// The ink of the label: white, read on the accent's own pill.
fn white() -> Hsla {
    Hsla::from(rgb(0xffffff))
}

/// The drag sprite's painter: page coordinates in, GPUI primitives out.
struct SpritePainter<'a> {
    window: &'a mut Window,
    app: &'a mut App,
    view: ViewState,
    viewport: Viewport,
}

impl SpritePainter<'_> {
    /// A page point on screen.
    fn at(&self, x: f64, y: f64) -> GPoint<f32> {
        page_to_screen(&self.view, self.viewport, x, y)
    }

    /// A page rectangle on screen, at least a pixel wide and high so a line
    /// root still shows.
    fn screen_box(&self, r: [f64; 4]) -> Bounds<Pixels> {
        let a = self.at(r[0], r[1]);
        let b = self.at(r[2], r[3]);
        Bounds::new(
            point(px(a.x.min(b.x)), px(a.y.min(b.y))),
            size(
                px((a.x - b.x).abs().max(1.0)),
                px((a.y - b.y).abs().max(1.0)),
            ),
        )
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

    /// The label's text, laid out at the label size in semibold.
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

    /// A readout: `text` in white on a pill in `fill`, top-left at `at`, kept
    /// inside the canvas.
    fn pill(&mut self, text: &str, at: GPoint<f32>, fill: Hsla) {
        let line = self.shape(text);
        let w = f32::from(line.width()) + PAD.x * 2.0;
        let h = LABEL_PT * LABEL_LINE + PAD.y * 2.0;
        let area = self.viewport.bounds();
        let (left, top) = (f32::from(area.left()), f32::from(area.top()));
        let x = at.x.clamp(left, (f32::from(area.right()) - w).max(left));
        let y = at.y.clamp(top, (f32::from(area.bottom()) - h).max(top));
        let b = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        self.fill_radii(b, PILL_RADIUS, fill);
        let _ = line.paint(
            point(px(x + PAD.x), px(y + PAD.y)),
            px(LABEL_PT * LABEL_LINE),
            TextAlign::Left,
            None,
            self.window,
            self.app,
        );
    }

    /// Draw the ghost: each dragged root's outline, the whole bounds filled and
    /// outlined, and the size label at its corner.
    fn draw(&mut self, s: &DragSprite) {
        let colour = accent();
        for r in s.outline_rects() {
            let b = self.screen_box(r);
            self.outline(b, ROOT_PX, colour.alpha(0.6));
        }
        let bounds = self.screen_box(s.rect());
        self.fill_radii(bounds, 0.0, colour.alpha(FILL_ALPHA));
        self.outline(bounds, GHOST_PX, colour);
        let at = point(
            f32::from(bounds.left()) + GAP,
            f32::from(bounds.top()) + GAP,
        );
        self.pill(&s.label, at, colour);
    }
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What the drag sprite layer remembers between frames.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragSpriteState {
    /// Where the canvas is: the layer's own bounds.
    pub viewport: Viewport,
}

impl Default for DragSpriteState {
    fn default() -> Self {
        Self {
            viewport: Viewport::empty(),
        }
    }
}

/// What the layer reads from the session in one go.
struct Read {
    /// The ghost of the drag in progress.
    sprite: DragSprite,
    /// The camera.
    view: ViewState,
}

/// The session's state, read once.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        sprite: DragSprite::of(ds)?,
        view: ds.view.clone(),
    })
}

/// The drag sprite's layer: the ghost of what a drag carries, over the canvas.
///
/// A plain element rather than an entity, and that is the whole design: it is
/// mounted over the canvas, and it must be drawn again whenever the canvas is
/// (a pan moves the ghost) so it must not be cached the way an entity's element
/// is. The state it remembers between frames therefore lives in a cell the
/// canvas owns.
pub struct DragSpriteLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// Where the canvas is.
    state: Rc<RefCell<DragSpriteState>>,
}

impl DragSpriteLayer {
    /// A layer over the canvas, with a state of its own.
    pub fn new(session: Rc<RefCell<Session>>) -> Self {
        Self::with_state(session, Rc::new(RefCell::new(DragSpriteState::default())))
    }

    /// A layer over the canvas with a state the canvas already owns.
    pub fn with_state(session: Rc<RefCell<Session>>, state: Rc<RefCell<DragSpriteState>>) -> Self {
        Self { session, state }
    }

    /// The layer's state, for a canvas that owns it.
    pub fn state(&self) -> Rc<RefCell<DragSpriteState>> {
        Rc::clone(&self.state)
    }

    /// The layer's element: the ghost, drawn over the canvas.
    pub fn element(self) -> impl IntoElement {
        let prepaint_state = Rc::clone(&self.state);
        let paint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        div()
            .id("drag-sprite-layer")
            .debug_selector(|| "drag-sprite-layer".to_string())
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

/// Draw the ghost of the drag in progress, if there is one.
fn paint(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<DragSpriteState>>,
    window: &mut Window,
    app: &mut App,
) {
    let Some(r) = read(session) else { return };
    let viewport = state.borrow().viewport;
    if viewport.size.0 <= 0.0 || viewport.size.1 <= 0.0 {
        return;
    }
    let mut painter = SpritePainter {
        window,
        app,
        view: r.view,
        viewport,
    };
    painter.draw(&r.sprite);
}
