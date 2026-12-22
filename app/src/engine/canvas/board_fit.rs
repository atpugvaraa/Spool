//! Board fit: the button that grows a shape back to fit its text.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/board_fit.rs`, which is
//! the specification: a round button with a down chevron on the bottom edge of
//! the one selected shape whose text is cut off. Clicking it grows the shape
//! to fit its text again.
//!
//! # The model
//!
//! [`shows`] is the session's part of the gate: the Move tool is on, it is not
//! busy, and the file can be edited. [`place`] is the rest: one shape is
//! selected, no text is being edited, its text is cut off - and the middle of
//! its bottom edge, in window coordinates, is on the canvas. [`FitButton`]
//! carries the answer, and its square is the same for the painter and the
//! pointer, so a button cannot be drawn where it cannot be clicked.
//!
//! # The command
//!
//! A click runs `board.fitShape` with the shape's id: there is no other write
//! path.
//!
//! # What is not here
//!
//! The reference's button is also reachable from the keyboard (Enter or Space
//! on the focused button, through its a11y node). Spool's canvas overlays have
//! no focus model yet, so only a click activates it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::{Session, ToolId, ViewState};
use gpui::{
    canvas, div, point, px, rgb, size, Bounds, Corners, Edges, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, PaintQuad, ParentElement, PathBuilder, Pixels,
    Point as GPoint, Styled, Window,
};
use serde_json::json;

use super::{page_to_screen, px_point, Viewport};
use crate::theme;

/// The button's radius, in points.
pub const RADIUS: f32 = 9.0;

/// The fit button, when it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitButton {
    /// The shape it fits.
    pub id: NodeId,
    /// The middle of the shape's bottom edge, in window coordinates.
    pub at: GPoint<f32>,
}

impl FitButton {
    /// The square the button takes.
    pub fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(
            point(px(self.at.x - RADIUS), px(self.at.y - RADIUS)),
            size(px(RADIUS * 2.0), px(RADIUS * 2.0)),
        )
    }
}

/// Whether the button may show at all: the Move tool is on and free, and the
/// file can be edited.
pub fn shows(session: &Session) -> bool {
    !session.tool.busy()
        && session.tool.tool == ToolId::Move
        && session.active_read_only().is_none()
}

/// The button, when it shows: one shape with cut-off text, selected alone.
pub fn place(
    doc: &Document,
    selection: &[NodeId],
    text_edit: bool,
    view: &ViewState,
    viewport: Viewport,
) -> Option<FitButton> {
    if text_edit {
        return None;
    }
    let [id] = selection else { return None };
    let id = *id;
    let n = doc
        .node(id)
        .filter(|_| figcraft_engine::board::cuts_text(doc, id))?;
    // The middle of its own bottom edge, wherever it or its parents are
    // rotated to.
    let p = doc.world_transform(id) * figcraft_geom::Point::new(n.width / 2.0, n.height);
    let at = page_to_screen(view, viewport, p.x, p.y);
    // Scrolled out of view: no button (it would float over the rest of the
    // window).
    let b = viewport.bounds();
    let (left, top) = (f32::from(b.origin.x), f32::from(b.origin.y));
    let (right, bottom) = (
        left + f32::from(b.size.width),
        top + f32::from(b.size.height),
    );
    if at.x < left + RADIUS
        || at.y < top + RADIUS
        || at.x > right - RADIUS
        || at.y > bottom - RADIUS
    {
        return None;
    }
    Some(FitButton { id, at })
}

/// The button over the canvas, and its click.
pub struct BoardFitLayer {
    session: Rc<RefCell<Session>>,
    viewport: Rc<Cell<Viewport>>,
}

impl BoardFitLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(session: Rc<RefCell<Session>>) -> Self {
        Self {
            session,
            viewport: Rc::new(Cell::new(Viewport {
                origin: point(0.0, 0.0),
                size: (0.0, 0.0),
            })),
        }
    }

    /// The layer's element: the button, and the pointer handler.
    pub fn element(self) -> impl IntoElement {
        let down_session = Rc::clone(&self.session);
        let down_viewport = Rc::clone(&self.viewport);
        let prepaint_viewport = Rc::clone(&self.viewport);
        let paint_session = Rc::clone(&self.session);
        let paint_viewport = Rc::clone(&self.viewport);
        div()
            .id("board-fit-layer")
            .debug_selector(|| "board-fit-layer".to_string())
            .absolute()
            .size_full()
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                on_mouse_down(&down_session, down_viewport.get(), event, window, cx);
            })
            .child(
                canvas(
                    move |bounds, _window, _app| {
                        prepaint_viewport.set(Viewport::new(bounds));
                        bounds
                    },
                    move |_bounds, _prepainted, window, _app| {
                        paint(&paint_session, paint_viewport.get(), window);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// The button the session shows, if any.
fn button(session: &Rc<RefCell<Session>>, viewport: Viewport) -> Option<FitButton> {
    let session = session.borrow();
    if !shows(&session) {
        return None;
    }
    let ds = session.ds().ok()?;
    place(
        &ds.doc,
        &ds.selection,
        ds.text_edit.is_some(),
        &ds.view,
        viewport,
    )
}

/// Run an engine command. There is no other write path.
fn run(session: &Rc<RefCell<Session>>, id: &str, params: serde_json::Value) {
    let mut session = session.borrow_mut();
    if let Err(error) = session.execute(id, &params) {
        eprintln!("spool_engine_command_failed id={id} error={error}");
    }
}

// --- the pointer -----------------------------------------------------------

fn on_mouse_down(
    session: &Rc<RefCell<Session>>,
    viewport: Viewport,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut gpui::App,
) {
    let Some(button) = button(session, viewport) else {
        return;
    };
    if !button.bounds().contains(&event.position) {
        return;
    }
    run(session, "board.fitShape", json!({ "ids": [button.id] }));
    cx.stop_propagation();
    window.refresh();
}

// --- the picture -----------------------------------------------------------

fn paint(session: &Rc<RefCell<Session>>, viewport: Viewport, window: &mut Window) {
    let Some(button) = button(session, viewport) else {
        return;
    };
    let accent = Hsla::from(rgb(theme::under_white(theme::canvas_accent(
        theme::tokens_now().canvas,
    ))));
    let hovered = button.bounds().contains(&window.mouse_position());
    // The reference darkens the accent on hover (`gamma_multiply`): the same
    // idea, a shorter lightness.
    let fill = if hovered {
        Hsla {
            l: accent.l * 0.85,
            ..accent
        }
    } else {
        accent
    };
    let white = Hsla::from(rgb(0xffffff));
    let mut p = FitPainter { window };
    p.circle(button.at, RADIUS, fill);
    p.circle_ring(button.at, RADIUS, white);
    p.chevron(button.at, white);
}

/// The button's painter: window coordinates in, GPUI primitives out.
struct FitPainter<'a> {
    window: &'a mut Window,
}

impl FitPainter<'_> {
    /// A filled circle.
    fn circle(&mut self, c: GPoint<f32>, radius: f32, fill: Hsla) {
        self.window.paint_quad(PaintQuad {
            bounds: Bounds::new(
                point(px(c.x - radius), px(c.y - radius)),
                size(px(radius * 2.0), px(radius * 2.0)),
            ),
            corner_radii: Corners::all(px(radius)),
            background: fill.into(),
            border_widths: Default::default(),
            border_color: clear(),
            border_style: Default::default(),
        });
    }

    /// A circle's outline, one point wide.
    fn circle_ring(&mut self, c: GPoint<f32>, radius: f32, colour: Hsla) {
        self.window.paint_quad(PaintQuad {
            bounds: Bounds::new(
                point(px(c.x - radius), px(c.y - radius)),
                size(px(radius * 2.0), px(radius * 2.0)),
            ),
            corner_radii: Corners::all(px(radius)),
            background: clear().into(),
            border_widths: Edges::all(px(1.0)),
            border_color: colour,
            border_style: Default::default(),
        });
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

    /// A chevron pointing down at `at`.
    fn chevron(&mut self, at: GPoint<f32>, ink: Hsla) {
        self.line(
            point(at.x - 3.0, at.y - 2.0),
            point(at.x, at.y + 2.0),
            1.2,
            ink,
        );
        self.line(
            point(at.x, at.y + 2.0),
            point(at.x + 3.0, at.y - 2.0),
            1.2,
            ink,
        );
    }
}

fn clear() -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use figcraft_doc::{
        BoardItem, BoardShape, FileKind, NodeKind, ShapeFit, TextAutoResize, TextData,
    };

    use super::*;

    /// A viewport over the top-left of the page, big enough to hold the shape.
    fn viewport() -> Viewport {
        Viewport {
            origin: point(0.0, 0.0),
            size: (400.0, 400.0),
        }
    }

    /// The default view, with page (0,0) at the viewport's top-left: the
    /// default centres the page in a 1200 x 800 window instead.
    fn view() -> ViewState {
        let mut view = ViewState::default();
        view.cx = view.vw / 2.0;
        view.cy = view.vh / 2.0;
        view
    }

    /// A board with one shape (160 x 80 at the page's origin) whose text is
    /// cut off: the state the button exists for.
    fn cut_shape() -> (Document, NodeId) {
        let mut doc = Document::new("test");
        doc.kind = FileKind::Board;
        let page = doc.add_page("Page 1");
        let shape = doc
            .create(page, NodeKind::Frame, "Shape", 0.0, 0.0, 160.0, 80.0)
            .expect("a shape");
        let text = doc
            .create(
                page,
                NodeKind::Text(TextData::default().into()),
                "Text",
                0.0,
                0.0,
                160.0,
                40.0,
            )
            .expect("a text");
        doc.reparent(text, shape, None).expect("the text is in it");
        if let Some(n) = doc.node_mut(shape) {
            n.board = Some(BoardItem::Shape {
                shape: BoardShape::Rectangle,
                fit: ShapeFit {
                    short: true,
                    cut: true,
                    ..Default::default()
                },
            });
        }
        if let Some(t) = doc.node_mut(text).and_then(|n| n.kind.text_mut()) {
            t.auto_resize = TextAutoResize::Truncate;
        }
        (doc, shape)
    }

    #[test]
    fn the_button_shows_under_the_one_cut_shape() {
        let (doc, shape) = cut_shape();
        assert!(
            figcraft_engine::board::cuts_text(&doc, shape),
            "the fixture cuts"
        );
        let view = view();
        let button = place(&doc, &[shape], false, &view, viewport()).expect("the button shows");
        assert_eq!(button.id, shape);
        // The bottom edge's middle (80, 80), in window coordinates.
        let expect = page_to_screen(&view, viewport(), 80.0, 80.0);
        assert_eq!(button.at, expect);
        assert_eq!(
            button.bounds(),
            Bounds::new(point(px(71.0), px(71.0)), size(px(18.0), px(18.0)))
        );
    }

    #[test]
    fn the_button_needs_one_selected_shape() {
        let (doc, shape) = cut_shape();
        let view = ViewState::default();
        assert!(place(&doc, &[], false, &view, viewport()).is_none());
        assert!(place(&doc, &[shape, shape], false, &view, viewport()).is_none());
    }

    #[test]
    fn the_button_waits_while_its_text_is_edited() {
        let (doc, shape) = cut_shape();
        assert!(place(&doc, &[shape], true, &ViewState::default(), viewport()).is_none());
    }

    #[test]
    fn the_button_needs_cut_off_text() {
        let (mut doc, shape) = cut_shape();
        let text = doc
            .node(shape)
            .and_then(|n| n.children.first().copied())
            .expect("its text");
        if let Some(t) = doc.node_mut(text).and_then(|n| n.kind.text_mut()) {
            t.auto_resize = TextAutoResize::Height;
        }
        assert!(place(&doc, &[shape], false, &ViewState::default(), viewport()).is_none());
    }

    #[test]
    fn the_button_stays_on_the_canvas() {
        let (doc, shape) = cut_shape();
        let away = Viewport {
            origin: point(-10_000.0, -10_000.0),
            size: (400.0, 400.0),
        };
        assert!(place(&doc, &[shape], false, &ViewState::default(), away).is_none());
    }

    #[test]
    fn the_button_needs_the_move_tool() {
        let mut session = Session::new();
        assert!(shows(&session), "a fresh session is the Move tool");
        session.tool.tool = ToolId::Marker;
        assert!(!shows(&session));
    }
}
