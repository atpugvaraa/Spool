//! A popover's placement and measurements, ported from figcraft's `ui-egui/src/popover.rs`: where
//! it opens against its anchor, how it is kept on screen, how tall its content may be, and where
//! a window beside the Design panel goes.
//!
//! The drawing - the card, its header, the X, the header drag - has no Spool surface yet; this is
//! the arithmetic it sits on, kept pure so it can be tested without a window.

use figcraft_geom::{Point, Rect};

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

/// The left x of a window `width` wide that floats beside the Design panel (`panel`, its x range)
/// `gap` out over the canvas: left of the panel, or right of it in a mirrored window.
pub fn beside_panel(panel: (f64, f64), width: f64, gap: f64, mirrored: bool) -> f64 {
    if mirrored {
        panel.1 + gap
    } else {
        panel.0 - gap - width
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
        assert_eq!(beside_panel(panel, 240.0, 8.0, false), 600.0 - 8.0 - 240.0);
        assert_eq!(beside_panel(panel, 240.0, 8.0, true), 1008.0);
    }
}
