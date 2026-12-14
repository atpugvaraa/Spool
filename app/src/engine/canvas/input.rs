//! Canvas input: the wheel's zoom and scroll arithmetic and the pointer's drop and keyboard
//! selection rules, ported from figcraft's `ui-egui/src/canvas/input.rs`.
//!
//! The pointer and key routing itself is inline in [`super::EngineCanvas`]; these are the rules
//! it reads, kept pure so they can be tested without a window.

use std::time::Instant;

use figcraft_doc::{BoardItem, NodeId};
use figcraft_engine::Session;
use figcraft_geom::Point;
use gpui::ScrollDelta;

/// The zoom factor for the opposite direction (Preferences ▸ Invert zoom direction): its
/// reciprocal. A factor that is zero, negative or not finite is left as it is.
pub fn invert_zoom_factor(zoom: f32) -> f32 {
    if zoom.is_finite() && zoom > 0.0 {
        1.0 / zoom
    } else {
        zoom
    }
}

/// Whether a scroll came from a mouse wheel: GPUI reports a wheel in lines and a trackpad in
/// pixels.
pub fn is_mouse_wheel(delta: ScrollDelta) -> bool {
    matches!(delta, ScrollDelta::Lines(_))
}

/// How long a pending click waits before it settles: the platform's double-click time. GPUI
/// exposes no option for it, so egui's default stands.
pub const DOUBLE_CLICK_SECS: f64 = 0.3;

/// The wait state after a frame of a pending click that started at `since` (if any) and is now
/// at `now`: when it began (the first frame starts the clock) and whether the double-click time
/// is over, so it may settle.
pub fn wait_click(since: Option<Instant>, now: Instant) -> (Option<Instant>, bool) {
    let since = since.unwrap_or(now);
    (
        Some(since),
        now.saturating_duration_since(since).as_secs_f64() >= DOUBLE_CLICK_SECS,
    )
}

/// What the pointer and Space are doing, for [`space_role`].
#[derive(Clone, Copy, Debug)]
pub struct SpaceInput {
    /// Space is down.
    pub down: bool,
    /// A button is held on the canvas.
    pub dragging: bool,
    /// The gesture under way moves layers.
    pub moves_layers: bool,
}

/// What Space means while the pointer is busy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceRole {
    /// Space is not held.
    Idle,
    /// Space held with no layer move: the drag pans the view.
    Pan,
    /// Space held while layers are being moved: they stay in their parent.
    Keep,
}

/// What Space means: a held Space pans, unless layers are being moved - then it keeps
/// them in their parent instead.
pub fn space_role(input: SpaceInput) -> SpaceRole {
    match (input.down, input.dragging, input.moves_layers) {
        (false, ..) => SpaceRole::Idle,
        (true, true, true) => SpaceRole::Keep,
        (true, ..) => SpaceRole::Pan,
    }
}

/// Scroll wheel zoom on a mouse wheel's frame: Cmd/Ctrl+wheel (the `zoom` egui carries)
/// becomes a scroll down, across with Shift, and a plain `wheel` becomes the zoom egui gives
/// Cmd/Ctrl+wheel at `speed`. Shift+wheel is left a sideways scroll, and nothing at all is
/// left alone.
pub fn swap_wheel(wheel: (f32, f32), zoom: f32, shift: bool, speed: f32) -> ((f32, f32), f32) {
    if zoom > 0.0 && (zoom - 1.0).abs() > 1e-6 && speed > 0.0 {
        return ((0.0, zoom.ln() / speed), 1.0);
    }
    if !shift && wheel != (0.0, 0.0) {
        return ((0.0, 0.0), (speed * (wheel.0 + wheel.1)).exp());
    }
    (wheel, zoom)
}

/// The one selected layer, when it is a mind map node on a board and a drop at `hover` (the
/// page point, from [`super::page_point`]) lands on it.
pub fn mind_drop_target(session: &Session, hover: Option<Point>) -> Option<NodeId> {
    let at = hover?;
    let ds = session.ds().ok()?;
    let [node] = ds.selection[..] else {
        return None;
    };
    if !figcraft_engine::board::is_board(&ds.doc)
        || !matches!(ds.doc.node(node)?.board, Some(BoardItem::MindNode { .. }))
    {
        return None;
    }
    ds.doc.world_bounds(node)?.contains(at).then_some(node)
}

/// A press ends the keyboard selection box and pick select: the pointer takes over from the
/// keyboard.
///
/// `key_box` is the selection box the keyboard draws (`[x0, y0, x1, y1]` in page space) and
/// `pick` is pick select (the document and the layer it points at). The reference reads egui's
/// `pointer.any_pressed()` itself; a GPUI canvas calls this from its mouse-down handler, which
/// is the press.
pub fn end_keyboard_box(key_box: &mut Option<[f64; 4]>, pick: &mut Option<(u64, NodeId)>) {
    *key_box = None;
    *pick = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::{Document, NodeKind};
    use gpui::{point, px};
    use serde_json::json;

    #[test]
    fn an_inverted_zoom_is_its_reciprocal() {
        assert_eq!(invert_zoom_factor(2.0), 0.5);
        assert_eq!(invert_zoom_factor(0.5), 2.0);
        assert_eq!(invert_zoom_factor(1.0), 1.0);
        for bad in [0.0, -2.0, f32::INFINITY] {
            assert_eq!(invert_zoom_factor(bad), bad, "{bad} is left as it is");
        }
        assert!(invert_zoom_factor(f32::NAN).is_nan());
    }

    #[test]
    fn a_wheel_comes_in_lines_and_a_trackpad_in_pixels() {
        assert!(is_mouse_wheel(ScrollDelta::Lines(point(0.0, 3.0))));
        assert!(!is_mouse_wheel(ScrollDelta::Pixels(point(
            px(0.0),
            px(3.0)
        ))));
    }

    #[test]
    fn a_pending_click_waits_out_the_double_click_time() {
        let start = Instant::now();
        let (since, ready) = wait_click(None, start);
        assert_eq!(since, Some(start), "the first frame starts the clock");
        assert!(!ready);
        let almost = start + std::time::Duration::from_secs_f64(DOUBLE_CLICK_SECS * 0.9);
        assert_eq!(wait_click(since, almost), (Some(start), false));
        let over = start + std::time::Duration::from_secs_f64(DOUBLE_CLICK_SECS);
        assert_eq!(wait_click(since, over), (Some(start), true));
    }

    #[test]
    fn space_pans_unless_it_is_keeping_moved_layers() {
        let role = |down, dragging, moves_layers| {
            space_role(SpaceInput {
                down,
                dragging,
                moves_layers,
            })
        };
        assert_eq!(role(false, true, true), SpaceRole::Idle, "not held");
        assert_eq!(role(true, false, false), SpaceRole::Pan, "held, no drag");
        assert_eq!(
            role(true, true, false),
            SpaceRole::Pan,
            "a resizing drag pans"
        );
        assert_eq!(
            role(true, true, true),
            SpaceRole::Keep,
            "moving layers keeps them"
        );
    }

    #[test]
    fn the_swap_keeps_the_reference_rates() {
        let speed = 1.0 / 200.0;
        // Cmd/Ctrl+wheel: egui's zoom back into the scroll it came from.
        let (scroll, zoom) = swap_wheel((0.0, 0.0), (speed * 40.0f32).exp(), false, speed);
        assert!((scroll.1 - 40.0).abs() < 1e-3 && scroll.0 == 0.0 && zoom == 1.0);
        // A plain wheel: the zoom egui gives Cmd/Ctrl+wheel.
        let (scroll, zoom) = swap_wheel((0.0, 40.0), 1.0, false, speed);
        assert!(scroll == (0.0, 0.0) && (zoom - (speed * 40.0f32).exp()).abs() < 1e-6);
        // Shift+wheel and nothing at all are left alone.
        assert_eq!(
            swap_wheel((40.0, 0.0), 1.0, true, speed),
            ((40.0, 0.0), 1.0)
        );
        assert_eq!(swap_wheel((0.0, 0.0), 1.0, false, speed), ((0.0, 0.0), 1.0));
    }

    /// A board with a mind map on it: `board.mindMap` leaves the map's first node selected.
    fn board_with_mind_map() -> (Session, NodeId) {
        let mut session = Session::new();
        session
            .execute("file.newBoard", &json!({ "name": "Ideas" }))
            .expect("a board opens");
        let out = session
            .execute("board.mindMap", &json!({ "x": 100.0, "y": 100.0 }))
            .expect("a mind map is made");
        let node = NodeId(out["id"].as_u64().expect("the first node's id"));
        (session, node)
    }

    /// The centre of `node`'s box on the page.
    fn centre(session: &Session, node: NodeId) -> Point {
        let b = session
            .doc()
            .expect("the session has a document")
            .world_bounds(node)
            .expect("the node has bounds");
        Point::new((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0)
    }

    #[test]
    fn a_drop_on_the_selected_mind_node_lands_on_it() {
        let (session, node) = board_with_mind_map();
        assert_eq!(
            mind_drop_target(&session, Some(centre(&session, node))),
            Some(node)
        );
    }

    #[test]
    fn a_drop_off_the_mind_node_or_with_no_pointer_misses_it() {
        let (session, node) = board_with_mind_map();
        let b = session
            .doc()
            .expect("the session has a document")
            .world_bounds(node)
            .expect("the node has bounds");
        let off = Point::new(b.x1 + 10.0, b.y1 + 10.0);
        assert_eq!(mind_drop_target(&session, Some(off)), None);
        assert_eq!(
            mind_drop_target(&session, None),
            None,
            "no pointer, no target"
        );
    }

    #[test]
    fn only_one_selected_mind_node_is_a_drop_target() {
        let (mut session, node) = board_with_mind_map();
        let at = centre(&session, node);
        let text = session
            .doc()
            .expect("the session has a document")
            .node(node)
            .and_then(|n| n.children.first().copied())
            .expect("the node has its text");

        session
            .execute("select.set", &json!({ "ids": [] }))
            .expect("nothing can be selected");
        assert_eq!(
            mind_drop_target(&session, Some(at)),
            None,
            "nothing selected"
        );

        session
            .execute("select.set", &json!({ "ids": [text] }))
            .expect("the text can be selected");
        assert_eq!(
            mind_drop_target(&session, Some(at)),
            None,
            "the text is not a mind node"
        );

        session
            .execute("select.set", &json!({ "ids": [node, text] }))
            .expect("both can be selected");
        assert_eq!(mind_drop_target(&session, Some(at)), None, "two selected");

        session
            .execute("select.set", &json!({ "ids": [node] }))
            .expect("the node can be selected");
        assert_eq!(mind_drop_target(&session, Some(at)), Some(node));
    }

    #[test]
    fn a_mind_node_is_a_drop_target_only_on_a_board() {
        let mut doc = Document::new("not-a-board");
        let page = doc.first_page().expect("a new document has a page");
        let id = doc
            .create(page, NodeKind::Frame, "Node", 10.0, 10.0, 100.0, 40.0)
            .expect("a frame can be created");
        doc.node_mut(id).expect("the frame is there").board = Some(BoardItem::MindNode {
            folded: false,
            kept_hidden: Default::default(),
        });
        let mut session = Session::with_document(doc);
        session
            .execute("select.set", &json!({ "ids": [id] }))
            .expect("the frame can be selected");
        assert_eq!(
            mind_drop_target(&session, Some(Point::new(50.0, 30.0))),
            None,
            "a mind node outside a board is no drop target"
        );
    }
}
