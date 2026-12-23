//! A popover's placement and measurements, ported from figcraft's `ui-egui/src/popover.rs`: where
//! it opens against its anchor, how it is kept on screen, how tall its content may be, and where
//! a window beside the Design panel goes.
//!
//! The drawing - the card, its header, the X, the header drag - has no Spool surface yet; this is
//! the arithmetic it sits on, kept pure so it can be tested without a window.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_geom::{Point, Rect};
use gpui::{
    div, prelude::*, px, rgb, AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window,
};

use crate::theme;

/// The default width: the colour picker's, and the one every detached panel shares.
pub const WIDTH: f64 = 240.0;
/// The header's height: the title's line and the X sit in it.
pub const HEADER_H: f64 = 40.0;
/// How far a lifted popover keeps off the screen's bottom (and its edges).
const SCREEN_GAP: f64 = 16.0;
/// The popover's gap from the screen's edges.
const EDGE: f64 = 8.0;

/// Where a popover of `size` opens against `anchor`: its right edge on the anchor's x, its top on
/// the anchor's y, lifted so its bottom keeps [`SCREEN_GAP`] off the screen's bottom.
pub fn open_pos(anchor: Point, size: (f64, f64), screen: Rect) -> Point {
    let bottom = screen.y1 - SCREEN_GAP;
    let y = if anchor.y + size.1 > bottom {
        bottom - size.1
    } else {
        anchor.y
    };
    Point::new(anchor.x - size.0, y)
}

/// `pos` kept inside `screen` (with the edge gap): whole when it fits, its top-left corner when
/// it doesn't.
pub fn clamp(pos: Point, size: (f64, f64), screen: Rect) -> Point {
    let (x0, y0) = (screen.x0 + EDGE, screen.y0 + EDGE);
    let x = pos.x.clamp(x0, (screen.x1 - size.0 - EDGE).max(x0));
    let y = pos.y.clamp(y0, (screen.y1 - size.1 - EDGE).max(y0));
    Point::new(x, y)
}

/// The height a popover's content is offered: the screen's, less the edge above and below.
///
/// egui offers an area the size it had last frame, so content that fills what it is offered (a
/// scrolling list) could only ever shrink: a search that narrowed a picker's list left it a few
/// rows high after the search was cleared. The list takes what it needs of this, and the
/// placement keeps the panel on the screen.
pub fn max_height(screen: Rect) -> f64 {
    (screen.height() - 2.0 * EDGE).max(HEADER_H)
}

/// Which side of the Design panel a floating window opens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelSide {
    /// Left of the panel: the usual layout.
    Left,
    /// Right of the panel, in a mirrored (right-to-left) window.
    Right,
}

/// The left x of a window `width` wide that floats beside the Design panel (`panel`, its x range)
/// `gap` out over the canvas: left of the panel, or right of it in a mirrored window.
pub fn beside_panel(panel: (f64, f64), width: f64, gap: f64, side: PanelSide) -> f64 {
    match side {
        PanelSide::Right => panel.1 + gap,
        PanelSide::Left => panel.0 - gap - width,
    }
}

/// Where a dragged popover's top-left is: the pointer at `at`, less how far into the card the
/// drag grabbed it.
pub fn dragged(offset: (f64, f64), at: Point) -> Point {
    Point::new(at.x - offset.0, at.y - offset.1)
}

/// The card's corner radius, as drawn.
const RADIUS: f32 = 13.0;

/// A floating card: a header (the title and a close X), a hairline under it, and one slot.
///
/// The placement is [`open_pos`] then [`clamp`]; the press-catching layer under it closes it on a
/// press outside the card. The header drag and the rects held out (the button that opened it) are
/// not built yet.
pub struct PopoverCard {
    title: String,
    anchor: Point,
    screen: Rect,
    width: f64,
    /// Rects a press in does not close it (the button that opened it).
    hold: Vec<Rect>,
}

impl PopoverCard {
    /// A card titled `title`, opening against `anchor` on `screen`.
    pub fn new(title: &str, anchor: Point, screen: Rect) -> Self {
        Self {
            title: title.to_owned(),
            anchor,
            screen,
            width: WIDTH,
            hold: Vec::new(),
        }
    }

    /// A press inside `rect` does not close it: the button that opened it.
    pub fn hold(mut self, rect: Rect) -> Self {
        self.hold.push(rect);
        self
    }

    /// `width` points wide instead of [`WIDTH`].
    pub fn width(mut self, width: f64) -> Self {
        self.width = width.max(1.0);
        self
    }

    /// The card and the layer under it that closes it on a press outside. `content` is the slot;
    /// `on_close` runs for the X and for that press.
    pub fn element<T: 'static>(
        self,
        content: impl IntoElement,
        on_close: impl Fn(&mut T, &mut Window, &mut Context<T>) + Clone + 'static,
        cx: &mut Context<T>,
    ) -> AnyElement {
        // The height is not known before layout, so the first frame opens from the anchor's top
        // and the clamp only keeps the width on screen (the lift waits for a measured height).
        let at = clamp(
            open_pos(self.anchor, (self.width, 0.0), self.screen),
            (self.width, 0.0),
            self.screen,
        );
        // Where the header drag put it, if it moved.
        let moved: Rc<RefCell<Option<Point>>> = Rc::new(RefCell::new(None));
        let shown = moved.borrow().unwrap_or(at);
        let hold = self.hold;
        let outside = on_close.clone();
        let layer = div()
            .id("popover-layer")
            .debug_selector(|| "popover-layer".to_owned())
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |host, event: &gpui::MouseDownEvent, window, cx| {
                    let pressed =
                        Point::new(f64::from(event.position.x), f64::from(event.position.y));
                    // A press on what opened it is held out: its own click toggles it shut.
                    if hold.iter().any(|rect| rect.contains(pressed)) {
                        return;
                    }
                    outside(host, window, cx);
                }),
            );
        let close = Rc::new(on_close);
        let x = Rc::clone(&close);
        let drag_offset: Rc<RefCell<Option<(f32, f32)>>> = Rc::new(RefCell::new(None));
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(HEADER_H as f32))
            .pl(px(16.0))
            .pr(px(8.0))
            .border_b_1()
            .border_color(rgb(theme::tokens_now().border))
            .id("popover-header")
            // The header is the drag handle: it moves the card, not a value in it.
            .on_drag((), {
                let offset = Rc::clone(&drag_offset);
                move |_, at, _, cx| {
                    *offset.borrow_mut() = Some((f32::from(at.x), f32::from(at.y)));
                    cx.new(|_| DragGhost)
                }
            })
            .on_drag_move::<()>({
                let moved = Rc::clone(&moved);
                let offset = Rc::clone(&drag_offset);
                let notify = cx.entity().downgrade();
                move |event, _window, app| {
                    let Some(offset) = *offset.borrow() else {
                        return;
                    };
                    let at = event.event.position;
                    *moved.borrow_mut() = Some(dragged(
                        (f64::from(offset.0), f64::from(offset.1)),
                        Point::new(f64::from(at.x), f64::from(at.y)),
                    ));
                    if let Some(notify) = notify.upgrade() {
                        notify.update(app, |_, cx| cx.notify());
                    }
                }
            })
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .text_color(rgb(theme::tokens_now().text))
                    .child(SharedString::from(self.title)),
            )
            .child(
                div()
                    .id("popover-close")
                    .debug_selector(|| "popover-close".to_owned())
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(24.0))
                    .h(px(24.0))
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child("×")
                    .on_click(cx.listener(move |host, _, window, cx| x(host, window, cx))),
            );
        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .child(layer)
            .child(
                div()
                    .id("popover-card")
                    .debug_selector(|| "popover-card".to_owned())
                    .absolute()
                    .left(px(shown.x as f32))
                    .top(px(shown.y as f32))
                    .w(px(self.width as f32))
                    .flex()
                    .flex_col()
                    .rounded(px(RADIUS))
                    .bg(rgb(theme::tokens_now().field))
                    .border_1()
                    .border_color(rgb(theme::tokens_now().border))
                    .shadow_lg()
                    // A press on the card is not outside it: it must not reach the
                    // layer behind, which closes on any press it sees.
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(header)
                    .child(div().p(px(16.0)).child(content)),
            )
            .into_any_element()
    }
}

/// A drag's own preview: the popover draws none, so it is empty.
struct DragGhost;

impl gpui::Render for DragGhost {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A screen 1000 by 800.
    fn screen() -> Rect {
        Rect::new(0.0, 0.0, 1000.0, 800.0)
    }

    #[test]
    fn a_popover_opens_left_of_its_anchor_and_lifts_off_the_bottom() {
        let size = (240.0, 400.0);
        let at = open_pos(Point::new(500.0, 100.0), size, screen());
        assert_eq!(at, Point::new(260.0, 100.0), "right edge on the anchor");
        // Low on the screen, it is lifted so its bottom keeps the gap.
        let low = open_pos(Point::new(500.0, 700.0), size, screen());
        assert_eq!(low.y, 800.0 - SCREEN_GAP - 400.0);
        assert_eq!(low.x, 260.0);
    }

    #[test]
    fn a_popover_is_kept_on_screen() {
        let size = (240.0, 400.0);
        let inside = Point::new(100.0, 200.0);
        assert_eq!(
            clamp(inside, size, screen()),
            inside,
            "a fitting popover stays"
        );
        let past = clamp(Point::new(-50.0, 5000.0), size, screen());
        assert_eq!(past.x, EDGE, "kept off the left edge");
        assert_eq!(past.y, 800.0 - 400.0 - EDGE, "and the bottom");
        // Bigger than the screen: the top-left corner wins.
        let huge = (2000.0, 2000.0);
        assert_eq!(
            clamp(Point::new(10.0, 10.0), huge, screen()),
            Point::new(EDGE, EDGE)
        );
    }

    #[test]
    fn the_content_is_offered_the_screen_less_its_edges() {
        assert_eq!(max_height(screen()), 800.0 - 2.0 * EDGE);
        // A tiny screen still offers the header.
        let tiny = Rect::new(0.0, 0.0, 100.0, 10.0);
        assert_eq!(max_height(tiny), HEADER_H);
    }

    #[test]
    fn a_window_beside_the_panel_is_left_of_it_or_right_in_a_mirrored_window() {
        let panel = (600.0, 1000.0);
        assert_eq!(
            beside_panel(panel, 240.0, 8.0, PanelSide::Left),
            600.0 - 8.0 - 240.0
        );
        assert_eq!(beside_panel(panel, 240.0, 8.0, PanelSide::Right), 1008.0);
    }

    #[test]
    fn a_dragged_card_follows_the_pointer_less_its_grab() {
        assert_eq!(
            dragged((10.0, 5.0), Point::new(100.0, 50.0)),
            Point::new(90.0, 45.0),
            "the grabbed point stays under the pointer"
        );
    }

    #[gpui::test]
    fn the_card_closes_on_its_x_and_on_a_press_outside(cx: &mut gpui::TestAppContext) {
        use std::cell::Cell;

        use gpui::{point, px, size, Modifiers, Render};

        struct Host {
            closed: Rc<Cell<bool>>,
        }

        impl Render for Host {
            fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let closed = Rc::clone(&self.closed);
                div().relative().size_full().child(
                    PopoverCard::new(
                        "Options",
                        Point::new(500.0, 100.0),
                        Rect::new(0.0, 0.0, 800.0, 600.0),
                    )
                    // The button that opened it: a press there is held out.
                    .hold(Rect::new(0.0, 0.0, 100.0, 100.0))
                    .element(
                        div().child("content"),
                        move |_: &mut Host, _: &mut Window, _: &mut Context<Host>| {
                            closed.set(true);
                        },
                        cx,
                    ),
                )
            }
        }

        let closed = Rc::new(Cell::new(false));
        let shown = Rc::clone(&closed);
        let (view, window) = crate::engine::ui::test_window(cx, move |_, _| Host { closed: shown });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(800.0), px(600.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        let card = window
            .debug_bounds("popover-card")
            .expect("the card is drawn");
        assert!(
            (f32::from(card.right()) - 500.0).abs() < 1.0,
            "its right edge is on the anchor: {card:?}"
        );
        window.simulate_mouse_down(
            point(px(10.0), px(10.0)),
            gpui::MouseButton::Left,
            Modifiers::none(),
        );
        window.run_until_parked();
        assert!(!closed.get(), "a press on what opened it does not close it");
        window.simulate_mouse_down(
            point(px(700.0), px(500.0)),
            gpui::MouseButton::Left,
            Modifiers::none(),
        );
        assert!(closed.get(), "a press outside closes it");
        closed.set(false);
        let x = window
            .debug_bounds("popover-close")
            .expect("the X is drawn");
        window.simulate_click(x.center(), Modifiers::none());
        window.run_until_parked();
        assert!(closed.get(), "the X closes it too");
    }
}
