//! The proto canvas: the prototype overlay's canvas-owned parts.
//!
//! Ported from figcraft's `ui-egui/src/canvas/proto_canvas.rs` and its
//! `overlay_ghost.rs`, minus what `panel_proto_editor` already owns. That
//! module has the wire model ([`crate::engine::panel_proto_editor::Noodle`],
//! `noodle_edges`, `curve_between`, `bezier`, `handles`, `target_at`), the
//! overlay that draws the wires and handles their gestures, and the commands
//! they run. This one adds the two pieces of figcraft's proto canvas that are
//! the canvas's alone:
//!
//! - the ghost of a manually placed overlay while the interaction editor has
//!   its Open overlay action open: the overlay frame drawn where it will open,
//!   draggable to move it, one undo step per drag;
//! - the wire drag's autopan: held near the canvas's edge, the view pans toward
//!   the pointer, so a frame off screen scrolls under it.
//!
//! # The ghost
//!
//! [`find_manual`] walks an interaction's action tree (conditional blocks too)
//! for the first Open overlay action with Manual position; [`manual`] reads it
//! with the trigger layer's origin and the offset it opens at;
//! [`editing`] is that for the interaction the editor has open;
//! [`ghost_rect`] puts the overlay frame on screen. [`Ghost`] is the gesture's
//! state: a press on the ghost starts a drag (one undo step, begun on the
//! press), a move writes the new offset through `proto.action.set` so the
//! action's X and Y follow it live, and the release commits the step.
//!
//! # What is not ported
//!
//! - The overlay's thumbnail: Spool has no thumbnail pipeline (see
//!   `panel_assets`), so the ghost is its frame, dimmed and outlined, rather
//!   than a picture of the overlay standing in for one.
//! - The per-document caches of the source layers and noodle edges: the wires
//!   are recomputed where they are drawn, and caching them is an optimization
//!   for a frame budget Spool has not measured.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::proto::{Action, OverlayPosition, MAX_ACTION_DEPTH};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::{Session, ViewState};
use figcraft_geom::Point;
use gpui::{
    point, px, size, Bounds, CursorStyle, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PathBuilder, Pixels, Point as GPoint, Window,
};
use serde_json::{json, Value};

use super::{page_to_screen, screen_to_page, Viewport};
use crate::engine::panel_proto_editor::{ProtoCommand, ProtoEditorState, Slot};

/// The undo step a ghost drag makes (the label of the command it runs).
pub const LABEL: &str = "Edit prototype action";

// ---------------------------------------------------------------------------
// The manual overlay
// ---------------------------------------------------------------------------

/// The Manual overlay action being edited.
#[derive(Clone, Debug)]
pub struct Manual {
    /// The action's slot: the layer, the interaction, and the path to the action.
    pub slot: Slot,
    /// The Open overlay action itself.
    pub action: Action,
    /// The layer the overlay shows.
    pub dest: NodeId,
    /// The trigger layer's top-left, in page units.
    pub origin: [f64; 2],
    /// The overlay's top-left from `origin`; without one, right below the trigger layer.
    pub offset: [f64; 2],
}

/// The first Open overlay action with Manual position in `actions` (conditional
/// blocks too); its path is left in `path`.
pub fn find_manual(actions: &[Action], path: &mut Vec<usize>, depth: usize) -> Option<Action> {
    for (i, action) in actions.iter().enumerate() {
        path.push(i);
        if matches!(
            action,
            Action::OpenOverlay {
                position: OverlayPosition::Manual,
                ..
            }
        ) {
            return Some(action.clone());
        }
        if let Action::Conditional { blocks } = action {
            if depth < MAX_ACTION_DEPTH {
                for (b, block) in blocks.iter().enumerate() {
                    let mut inner = vec![b];
                    if let Some(found) = find_manual(&block.actions, &mut inner, depth + 1) {
                        path.extend(inner);
                        return Some(found);
                    }
                }
            }
        }
        path.pop();
    }
    None
}

/// The Manual overlay of interaction `k` of `node`, if it has one.
pub fn manual(doc: &Document, node: NodeId, k: usize) -> Option<Manual> {
    let interaction = doc.node(node)?.interactions.get(k)?;
    let mut path = Vec::new();
    let action = find_manual(&interaction.actions, &mut path, 0)?;
    let Action::OpenOverlay { dest, offset, .. } = &action else {
        return None;
    };
    let trigger = doc.world_bounds(node)?;
    let (dest, offset) = (*dest, offset.unwrap_or([0.0, trigger.height()]));
    Some(Manual {
        slot: Slot { node, k, path },
        action,
        dest,
        origin: [trigger.x0, trigger.y0],
        offset,
    })
}

/// The Manual overlay the interaction editor has open on `page`.
pub fn editing(doc: &Document, page: NodeId, open: Option<(NodeId, usize)>) -> Option<Manual> {
    let (node, k) = open?;
    if doc.page_of(node) != Some(page) {
        return None;
    }
    manual(doc, node, k)
}

/// Where the overlay frame opens, on screen.
pub fn ghost_rect(
    doc: &Document,
    view: &ViewState,
    viewport: Viewport,
    m: &Manual,
) -> Option<Bounds<Pixels>> {
    let b = doc.world_bounds(m.dest)?;
    let x = m.origin[0] + m.offset[0];
    let y = m.origin[1] + m.offset[1];
    let a = page_to_screen(view, viewport, x, y);
    let c = page_to_screen(view, viewport, x + b.width(), y + b.height());
    Some(Bounds::new(
        point(px(a.x.min(c.x)), px(a.y.min(c.y))),
        size(px((a.x - c.x).abs()), px((a.y - c.y).abs())),
    ))
}

/// Where the dragged ghost's top-left goes: the offset it started at plus how
/// far the pointer moved since it was grabbed, rounded to whole page units and
/// clamped to a range no real document leaves.
pub fn dragged_offset(grab: [f64; 2], start: [f64; 2], at: Point) -> [f64; 2] {
    [
        (start[0] + at.x - grab[0])
            .round()
            .clamp(-100_000.0, 100_000.0),
        (start[1] + at.y - grab[1])
            .round()
            .clamp(-100_000.0, 100_000.0),
    ]
}

/// `action` with its overlay offset set to `offset`: the drag's edit.
pub fn with_offset(action: &Action, offset: [f64; 2]) -> Action {
    let mut action = action.clone();
    if let Action::OpenOverlay { offset: at, .. } = &mut action {
        *at = Some(offset);
    }
    action
}

// ---------------------------------------------------------------------------
// The ghost gesture
// ---------------------------------------------------------------------------

/// A ghost being dragged: the action at the press, the page point grabbed, and
/// the last offset set.
#[derive(Clone, Debug)]
struct Drag {
    slot: Slot,
    action: Action,
    grab: [f64; 2],
    start: [f64; 2],
    last: [f64; 2],
}

/// The session state the ghost reads in one go.
struct Read {
    doc: Arc<Document>,
    page: NodeId,
    view: ViewState,
}

/// The session's document, page and camera, read once.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        doc: ds.doc.clone(),
        page: ds.page,
        view: ds.view.clone(),
    })
}

/// The ghost of a manually placed overlay: its drag, if one is under way.
///
/// The canvas owns it in a cell beside the prototype editor's state, because
/// it remembers between frames and is redrawn with the canvas.
#[derive(Debug, Default)]
pub struct Ghost {
    drag: Option<Drag>,
}

impl Ghost {
    /// A ghost that has seen nothing yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a drag is under way.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// A press on the ghost starts its drag, as one undo step. Returns whether
    /// it took the press.
    pub fn on_mouse_down(
        &mut self,
        session: &Rc<RefCell<Session>>,
        state: &ProtoEditorState,
        event: &MouseDownEvent,
        window: &mut Window,
    ) -> bool {
        if event.button != MouseButton::Left || self.drag.is_some() {
            return false;
        }
        let viewport = state.viewport;
        let at = point(f32::from(event.position.x), f32::from(event.position.y));
        if !viewport.contains(at) {
            return false;
        }
        let Some(r) = read(session) else {
            return false;
        };
        let Some(m) = editing(&r.doc, r.page, state.open) else {
            return false;
        };
        if !ghost_rect(&r.doc, &r.view, viewport, &m).is_some_and(|g| g.contains(&event.position)) {
            return false;
        }
        if session.borrow_mut().begin_interaction(LABEL).is_err() {
            return false;
        }
        let grabbed = screen_to_page(&r.view, viewport, at);
        self.drag = Some(Drag {
            slot: m.slot,
            action: m.action,
            grab: [grabbed.x, grabbed.y],
            start: m.offset,
            last: m.offset,
        });
        if let Some(hitbox) = state.hitbox.as_ref() {
            window.capture_pointer(hitbox.id);
        }
        window.refresh();
        true
    }

    /// A move while the ghost is dragged follows the pointer; the action's
    /// offset is written live. Returns whether it took the move.
    pub fn on_mouse_move(
        &mut self,
        session: &Rc<RefCell<Session>>,
        state: &ProtoEditorState,
        event: &MouseMoveEvent,
        window: &mut Window,
    ) -> bool {
        let Some(mut drag) = self.drag.take() else {
            return false;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.drag = Some(drag);
            return self.end(session, window);
        }
        let Some(r) = read(session) else {
            self.drag = Some(drag);
            return false;
        };
        let at = point(f32::from(event.position.x), f32::from(event.position.y));
        drag_to(session, &r, state.viewport, &mut drag, at);
        self.drag = Some(drag);
        if let Some(hitbox) = state.hitbox.as_ref() {
            window.set_cursor_style(CursorStyle::ClosedHand, hitbox);
        }
        window.refresh();
        true
    }

    /// The release ends the drag and commits it. Returns whether it took the release.
    pub fn on_mouse_up(
        &mut self,
        session: &Rc<RefCell<Session>>,
        event: &MouseUpEvent,
        window: &mut Window,
    ) -> bool {
        if event.button != MouseButton::Left {
            return false;
        }
        self.end(session, window)
    }

    /// End a drag under way, as one undo step. Also called when the Prototype
    /// tab closes under a drag.
    pub fn end(&mut self, session: &Rc<RefCell<Session>>, window: &mut Window) -> bool {
        if self.drag.take().is_none() {
            return false;
        }
        let _ = session.borrow_mut().commit_interaction();
        window.release_pointer();
        window.refresh();
        true
    }

    /// Draw the ghost of the Manual overlay being edited: the overlay's frame,
    /// dimmed, outlined in the accent, and give the pointer its cursor.
    pub fn paint(
        &self,
        session: &Rc<RefCell<Session>>,
        state: &ProtoEditorState,
        window: &mut Window,
        bounds: Bounds<Pixels>,
    ) {
        let Some(r) = read(session) else {
            return;
        };
        let Some(m) = editing(&r.doc, r.page, state.open) else {
            return;
        };
        let Some(rect) = ghost_rect(&r.doc, &r.view, state.viewport, &m) else {
            return;
        };
        let accent = accent();
        // Spool has no thumbnail pipeline: the ghost is the overlay's frame,
        // dimmed and outlined, and not a picture of the overlay.
        fill_rect(window, rect, accent.alpha(0.12));
        stroke_rect(window, rect, 1.5, accent);
        let pointer = window.mouse_position();
        if bounds.contains(&pointer) && (rect.contains(&pointer) || self.drag.is_some()) {
            if let Some(hitbox) = state.hitbox.as_ref() {
                let style = if self.drag.is_some() {
                    CursorStyle::ClosedHand
                } else {
                    CursorStyle::OpenHand
                };
                window.set_cursor_style(style, hitbox);
            }
        }
    }
}

/// Move the dragged ghost so the grabbed point is under `at`.
fn drag_to(
    session: &Rc<RefCell<Session>>,
    r: &Read,
    viewport: Viewport,
    drag: &mut Drag,
    at: GPoint<f32>,
) {
    let page = screen_to_page(&r.view, viewport, at);
    let offset = dragged_offset(drag.grab, drag.start, page);
    if offset == drag.last {
        return;
    }
    let action = with_offset(&drag.action, offset);
    let command = ProtoCommand::at(&drag.slot, "proto.action.set", json!({ "action": action }));
    run(session, &command);
    drag.last = offset;
}

// ---------------------------------------------------------------------------
// The wire's autopan
// ---------------------------------------------------------------------------

/// One frame of a wire drag's autopan: with the pointer at `at`, the view pans
/// toward the canvas's edge by [`super::autopan::pan_delta`]'s amount, and the
/// canvas is told to repaint. Returns whether the view moved.
///
/// figcraft calls this from the proto canvas's input with egui's frame clock;
/// here the caller owns the frame and hands its length in, as the autopan layer
/// does. The connection's end stays under the pointer and its start stays on
/// its layer, because both are read from the view each frame.
pub fn pan(session: &Rc<RefCell<Session>>, at: GPoint<f32>, viewport: Viewport, dt: f64) -> bool {
    let mut session = session.borrow_mut();
    let Ok(ds) = session.ds_mut() else {
        return false;
    };
    let (dx, dy) = super::autopan::pan_delta(&ds.view, at, viewport, dt);
    if dx == 0.0 && dy == 0.0 {
        return false;
    }
    ds.view.cx += dx;
    ds.view.cy += dy;
    ds.revision += 1;
    true
}

// ---------------------------------------------------------------------------
// Commands and primitives
// ---------------------------------------------------------------------------

/// Run a prototype command. There is no other write path.
fn run(session: &Rc<RefCell<Session>>, command: &ProtoCommand) -> Option<Value> {
    let mut session = session.borrow_mut();
    match session.execute(command.id, &command.params) {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!(
                "spool_engine_command_failed id={} error={error}",
                command.id
            );
            None
        }
    }
}

/// The prototype accent: the selection colour, so the ghost reads as an editor
/// object and never as artwork.
fn accent() -> Hsla {
    Hsla::from(gpui::rgb(crate::theme::tokens_now().accent))
}

/// A rectangle's outline in the window.
fn stroke_rect(window: &mut Window, bounds: Bounds<Pixels>, width: f32, colour: Hsla) {
    if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
        return;
    }
    let mut builder = PathBuilder::stroke(px(width));
    rect_path(&mut builder, bounds);
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

/// A rectangle filled in the window.
fn fill_rect(window: &mut Window, bounds: Bounds<Pixels>, colour: Hsla) {
    if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
        return;
    }
    let mut builder = PathBuilder::fill();
    rect_path(&mut builder, bounds);
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

/// A rectangle's four corners as a closed path.
fn rect_path(builder: &mut PathBuilder, bounds: Bounds<Pixels>) {
    let a = bounds.origin;
    let b = bounds.bottom_right();
    builder.move_to(a);
    builder.line_to(point(b.x, a.y));
    builder.line_to(b);
    builder.line_to(point(a.x, b.y));
    builder.close();
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::BTreeMap;

    use figcraft_doc::proto::{
        ConditionalBlock, Easing, Interaction, OverlayAnchor, Transition, Trigger,
    };
    use figcraft_doc::NodeKind;
    use gpui::point;

    // --- fixtures ---------------------------------------------------------

    /// A session over `doc`, at 100% on a 1200x900 canvas showing the page's origin.
    fn session(doc: Document) -> Rc<RefCell<Session>> {
        let session = Rc::new(RefCell::new(Session::with_document(doc)));
        {
            let mut session = session.borrow_mut();
            let ds = session.ds_mut().expect("a document");
            ds.view.vw = 1200.0;
            ds.view.vh = 900.0;
            ds.view.cx = 0.0;
            ds.view.cy = 0.0;
            ds.view.zoom = 1.0;
        }
        session
    }

    /// The camera and viewport the tests draw into.
    fn camera(session: &Rc<RefCell<Session>>) -> (ViewState, Viewport) {
        let session = session.borrow();
        let view = session.ds().expect("a document").view.clone();
        (
            view,
            Viewport {
                origin: point(0.0, 0.0),
                size: (1200.0, 900.0),
            },
        )
    }

    /// An Open overlay action.
    fn overlay(dest: NodeId, position: OverlayPosition, offset: Option<[f64; 2]>) -> Action {
        Action::OpenOverlay {
            dest,
            position,
            close_on_outside: true,
            background: None,
            offset,
            anchor: OverlayAnchor::Screen,
        }
    }

    /// An interaction holding `actions`, as the document stores it.
    fn interaction(actions: Vec<Action>) -> Interaction {
        Interaction {
            trigger: Trigger::default(),
            actions,
            transition: Transition::default(),
            duration_ms: 300,
            easing: Easing::default(),
            delay_ms: 0,
            bound: BTreeMap::new(),
        }
    }

    /// A manual overlay of `dest` on `btn`, at `offset`.
    fn manual_overlay(dest: NodeId, offset: [f64; 2]) -> Manual {
        Manual {
            slot: Slot::new(dest, 0, vec![0]),
            action: overlay(dest, OverlayPosition::Manual, Some(offset)),
            dest,
            origin: [40.0, 30.0],
            offset,
        }
    }

    // --- finding the manual overlay ---------------------------------------

    #[test]
    fn a_manual_overlay_is_found_through_conditional_blocks() {
        let d = NodeId(9);
        let centred = overlay(d, OverlayPosition::Center, None);
        let mut path = Vec::new();
        assert!(find_manual(std::slice::from_ref(&centred), &mut path, 0).is_none());
        assert!(path.is_empty(), "the path is left as it was found");
        let nested = Action::Conditional {
            blocks: vec![
                ConditionalBlock {
                    condition: None,
                    actions: vec![centred.clone()],
                },
                ConditionalBlock {
                    condition: None,
                    actions: vec![Action::Back, overlay(d, OverlayPosition::Manual, None)],
                },
            ],
        };
        let found = find_manual(&[centred, nested], &mut path, 0);
        assert!(matches!(
            found,
            Some(Action::OpenOverlay {
                position: OverlayPosition::Manual,
                ..
            })
        ));
        assert_eq!(path, vec![1, 1, 1], "the block's path is the action's");
    }

    #[test]
    fn a_manual_overlay_measures_from_its_trigger_layer() {
        let mut doc = Document::new("Project");
        let page = doc.pages[0];
        let b = doc
            .create(page, NodeKind::Frame, "B", 300.0, 0.0, 100.0, 80.0)
            .expect("a frame");
        let btn = doc
            .create(page, NodeKind::Rectangle, "btn", 5.0, 7.0, 50.0, 20.0)
            .expect("a layer");
        doc.node_mut(btn)
            .expect("the layer")
            .interactions
            .push(interaction(vec![overlay(b, OverlayPosition::Manual, None)]));
        let m = manual(&doc, btn, 0).expect("a manual overlay");
        assert_eq!(
            (m.origin, m.offset, m.dest),
            ([5.0, 7.0], [0.0, 20.0], b),
            "without an offset it opens right below the trigger"
        );
        assert_eq!(m.slot.path, vec![0]);
    }

    #[test]
    fn the_editor_opens_a_ghost_only_on_the_page_it_is_drawn_on() {
        let doc = Document::new("Project");
        let page = doc.pages[0];
        assert!(editing(&doc, page, None).is_none());
        assert!(
            editing(&doc, page, Some((NodeId(99), 0))).is_none(),
            "a layer the document does not have"
        );
    }

    // --- the ghost on screen ----------------------------------------------

    #[test]
    fn the_ghost_is_the_dest_frame_at_the_offset_from_the_trigger() {
        let mut doc = Document::new("Project");
        let page = doc.pages[0];
        let b = doc
            .create(page, NodeKind::Frame, "B", 300.0, 100.0, 160.0, 100.0)
            .expect("a frame");
        let (view, viewport) = camera(&session(Document::new("Camera")));
        let m = manual_overlay(b, [10.0, 20.0]);
        let r = ghost_rect(&doc, &view, viewport, &m).expect("a rect");
        assert_eq!(
            (f32::from(r.size.width), f32::from(r.size.height)),
            (160.0, 100.0),
            "the overlay frame's own size"
        );
        let moved = manual_overlay(b, [30.0, 50.0]);
        let r2 = ghost_rect(&doc, &view, viewport, &moved).expect("a rect");
        assert_eq!(f32::from(r2.origin.x - r.origin.x), 20.0);
        assert_eq!(f32::from(r2.origin.y - r.origin.y), 30.0);
    }

    #[test]
    fn a_drag_moves_the_offset_by_the_pointer_travel() {
        assert_eq!(
            dragged_offset([10.0, 10.0], [5.0, 7.0], Point::new(70.0, 55.0)),
            [65.0, 52.0]
        );
        assert_eq!(
            dragged_offset([0.0, 0.0], [0.0, 0.0], Point::new(10.4, 10.6)),
            [10.0, 11.0],
            "whole page units"
        );
        assert_eq!(
            dragged_offset([0.0, 0.0], [0.0, 0.0], Point::new(1e9, -1e9)),
            [100_000.0, -100_000.0],
            "clamped"
        );
    }

    #[test]
    fn a_dragged_action_carries_its_new_offset() {
        let action = overlay(NodeId(7), OverlayPosition::Manual, Some([1.0, 2.0]));
        let moved = with_offset(&action, [3.0, 4.0]);
        match moved {
            Action::OpenOverlay { offset, .. } => assert_eq!(offset, Some([3.0, 4.0])),
            other => panic!("not an overlay: {other:?}"),
        }
        match action {
            Action::OpenOverlay { offset, .. } => {
                assert_eq!(offset, Some([1.0, 2.0]), "the original is untouched")
            }
            other => panic!("not an overlay: {other:?}"),
        }
    }

    // --- the wire's autopan ------------------------------------------------

    #[test]
    fn a_wire_held_at_the_edge_pans_the_view() {
        let session = session(Document::new("Project"));
        let (_, viewport) = camera(&session);
        assert!(
            pan(&session, point(0.0, 300.0), viewport, 0.1),
            "at the left edge"
        );
        let cx = session.borrow().ds().expect("a document").view.cx;
        assert!(
            (cx + 60.0).abs() < 1e-9,
            "600 px/s left for 0.1 s at 100%: {cx}"
        );
        assert!(
            !pan(&session, point(600.0, 450.0), viewport, 0.1),
            "the middle pulls nowhere"
        );
        assert_eq!(session.borrow().ds().expect("a document").view.cx, cx);
        assert!(!pan(&session, point(0.0, 300.0), viewport, 0.0), "no time");
    }
}
