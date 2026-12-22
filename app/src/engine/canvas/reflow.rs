//! Layers glide when a drag rearranges an auto layout frame.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/reflow.rs`, which is the
//! specification: while layers are dragged within, into or out of a frame whose
//! auto layout places its children, the move's preview puts the other children
//! in their new places at once; the canvas draws each of them gliding there from
//! where it showed instead, over a short ease-out. Only the pixels glide: the
//! document, hit testing, the selection and the final layout are the live
//! document's, and a glide still on its way when the drag ends finishes where
//! the layout put the layer.
//!
//! # What this layer decides, and what it does not
//!
//! This file decides *when* to ask for a glide, not how to lay anything out.
//! The layout is the engine's: [`moved_frames`] reads the engine's gesture
//! ([`DocState::interaction`]) and asks which frames an auto layout move
//! rearranges, and [`Reflow::track`] compares where the layout put each child
//! with where it was, starting a glide only for a layer that jumped.
//!
//! # Where it is mounted
//!
//! The canvas owns a [`Reflow`] and calls [`step`] once per paint, before it
//! requests a render: the render request is for the document [`Reflow::shown`]
//! returns (the live one when nothing glides), and while [`Reflow::gliding`] is
//! true the canvas asks for another frame so the glide keeps moving.
//!
//! # What is not here
//!
//! Spool has no reduced-motion preference yet: [`Motion`] carries the switch
//! ([`Motion::Snap`]) and the mount passes [`Motion::Animate`] until a
//! preference exists to pass something else. The reference's drag-UI tests are
//! not ported either: this module has no GPUI drag harness, so the tests drive
//! the model and the integration directly through the engine's `Session`.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::{DocState, Session};
use figcraft_geom::{translation, Affine, Vec2};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// How long a layer takes to reach its new place (seconds).
pub const GLIDE_SECS: f64 = 0.18;

/// Jumps shorter than this (page units) are not animated.
const MIN_JUMP: f64 = 1e-3;

// ---------------------------------------------------------------------------
// Motion
// ---------------------------------------------------------------------------

/// Whether layers glide to where the layout put them, or snap there.
///
/// figcraft's `animate` flag, named: the reference passes `!app.reduce_motion()`
/// as a boolean, and a boolean argument at a call site does not say which way
/// round it is. Spool has no reduced-motion preference yet, so the mount passes
/// [`Motion::Animate`]; when one arrives it chooses between these two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// Glide over [`GLIDE_SECS`], eased out.
    Animate,
    /// Reduced motion: put the layers where the layout has them at once.
    Snap,
}

impl Motion {
    /// Whether a jump starts a glide.
    fn animates(self) -> bool {
        matches!(self, Self::Animate)
    }
}

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// One layer on its way: it showed `from` (page units) away from where the
/// layout put it at `start`.
#[derive(Clone, Copy, Debug)]
struct Glide {
    from: Vec2,
    start: Instant,
}

impl Glide {
    /// How far from its place the layer shows at `now`, or `None` once it has
    /// arrived.
    fn offset(&self, now: Instant) -> Option<Vec2> {
        let t = now.saturating_duration_since(self.start).as_secs_f64() / GLIDE_SECS;
        (t < 1.0).then(|| self.from * (1.0 - ease_out(t)))
    }
}

/// Cubic ease-out: fast away, slow into place.
fn ease_out(t: f64) -> f64 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// The gliding layers of the canvas, and the document drawn with them on their
/// way.
#[derive(Default)]
pub struct Reflow {
    /// The file and page followed: another one starts over.
    of: Option<(u64, NodeId)>,
    /// Where each child of the followed frames was last frame (page units).
    at: HashMap<NodeId, Vec2>,
    /// The layers still on their way, and where from.
    glides: HashMap<NodeId, Glide>,
    /// The live document this frame's glided one was made from, and that one.
    shown: Option<(Arc<Document>, Arc<Document>)>,
}

impl Reflow {
    /// Follow the children of `frames` in `doc` (leaving out `skip`) at `now`:
    /// one the layout placed elsewhere since the last frame starts gliding
    /// there from where it showed. A child seen for the first time is compared
    /// with where it was in `before` (the document the drag started from).
    /// Under [`Motion::Snap`] nothing glides.
    ///
    /// `of` names the file and page: following another one starts over, so a
    /// glide never crosses documents.
    #[expect(
        clippy::too_many_arguments,
        reason = "the reference's signature: every fact a glide compares is named at the call site"
    )]
    pub fn track(
        &mut self,
        of: (u64, NodeId),
        doc: &Document,
        before: Option<&Document>,
        frames: &[NodeId],
        skip: &[NodeId],
        now: Instant,
        motion: Motion,
    ) {
        if self.of != Some(of) {
            *self = Self {
                of: Some(of),
                ..Self::default()
            };
        }
        let animates = motion.animates();
        self.glides.retain(|id, g| {
            animates && doc.contains(*id) && !skip.contains(id) && g.offset(now).is_some()
        });
        // The children of the followed frames, and every layer followed last
        // frame or still on its way, wherever it is now: a cancelled drag, or
        // one that left a frame it passed through, moves those back, and each
        // glides from where it shows instead of keeping an offset meant for
        // another place (or snapping). A layer outside the followed frames is
        // checked this once and then forgotten unless it glides: after the drag
        // nothing is followed, so a later edit (a frame moved from the Design
        // panel) animates nothing.
        let now_in: HashSet<NodeId> = frames
            .iter()
            .filter_map(|f| doc.node(*f))
            .flat_map(|f| f.children.iter().copied())
            .collect();
        let earlier = self
            .at
            .keys()
            .chain(self.glides.keys())
            .copied()
            .filter(|c| doc.contains(*c));
        let mut seen = HashSet::new();
        let follow: Vec<NodeId> = now_in
            .iter()
            .copied()
            .chain(earlier)
            .filter(|c| !skip.contains(c) && seen.insert(*c))
            .collect();
        let mut at = HashMap::new();
        for c in follow {
            let p = place(doc, c);
            let was = self
                .at
                .get(&c)
                .copied()
                .or_else(|| before.filter(|b| b.contains(c)).map(|b| place(b, c)));
            if let (true, Some(was)) = (animates, was) {
                let jump = was - p;
                if jump.hypot() > MIN_JUMP && jump.hypot().is_finite() {
                    let showing = self
                        .glides
                        .get(&c)
                        .and_then(|g| g.offset(now))
                        .unwrap_or(Vec2::ZERO);
                    self.glides.insert(
                        c,
                        Glide {
                            from: showing + jump,
                            start: now,
                        },
                    );
                }
            }
            if now_in.contains(&c) || self.glides.contains_key(&c) {
                at.insert(c, p);
            }
        }
        self.at = at;
    }

    /// Whether a layer is still on its way at `now`.
    pub fn gliding(&self, now: Instant) -> bool {
        self.glides.values().any(|g| g.offset(now).is_some())
    }

    /// Make the document drawn this frame: `doc` with the gliding layers where
    /// they show at `now`.
    pub fn build(&mut self, doc: &Arc<Document>, now: Instant) {
        self.shown = glided(doc, &self.glides, now).map(|g| (doc.clone(), Arc::new(g)));
    }

    /// The document to draw for `doc`: the glided one made from it this frame,
    /// if any.
    pub fn shown(&self, doc: &Arc<Document>) -> Option<Arc<Document>> {
        self.shown
            .as_ref()
            .filter(|(base, _)| Arc::ptr_eq(base, doc))
            .map(|(_, g)| g.clone())
    }
}

/// Where a layer is on the page: its world transform's translation.
fn place(doc: &Document, id: NodeId) -> Vec2 {
    translation(doc.world_transform(id)).to_vec2()
}

/// `doc` with each gliding layer moved by its offset at `now`, or `None` when
/// none is on its way.
fn glided(doc: &Document, glides: &HashMap<NodeId, Glide>, now: Instant) -> Option<Document> {
    let moves: HashMap<NodeId, Vec2> = glides
        .iter()
        .filter_map(|(id, g)| Some((*id, g.offset(now)?)))
        .filter(|(id, _)| doc.contains(*id))
        .collect();
    if moves.is_empty() {
        return None;
    }
    let mut out = doc.clone();
    for (&id, &offset) in &moves {
        // Offsets are where each layer shows on the page; a gliding frame above
        // it already carries it by that frame's own offset (a child of an inner
        // auto layout frame that moves too).
        let by = offset - carried(doc, id, &moves);
        let parent = doc
            .node(id)
            .and_then(|n| n.parent)
            .map_or(Affine::IDENTITY, |p| doc.world_transform(p));
        let d = parent.inverse() * Affine::translate(by) * parent;
        if let Some(n) = out.node_mut(id) {
            n.transform = d * n.transform;
        }
    }
    Some(out)
}

/// How far the gliding layers above `id` move it on the page: the offset of the
/// nearest one. Each offset is where that layer shows on the page, so it already
/// holds what the gliding layers above it move it by; adding theirs as well
/// would count them twice.
fn carried(doc: &Document, id: NodeId, moves: &HashMap<NodeId, Vec2>) -> Vec2 {
    let mut up = doc.node(id).and_then(|n| n.parent);
    // A parent chain is never deeper than the document has layers (a cycle
    // stops there).
    for _ in 0..doc.node_count() {
        let Some(p) = up else { break };
        if let Some(by) = moves.get(&p) {
            return *by;
        }
        up = doc.node(p).and_then(|n| n.parent);
    }
    Vec2::ZERO
}

// ---------------------------------------------------------------------------
// The integration
// ---------------------------------------------------------------------------

/// The auto layout frames a move rearranges: those that place the dragged
/// layers now, and those they started in (dragged out, the rest close the gap).
///
/// Read off the engine's gesture, never off the pointer: only a Move or a
/// Duplicate preview rearranges a layout, and the frames are the ones whose
/// children the layout re-places.
fn moved_frames(ds: &DocState) -> Vec<NodeId> {
    let Some(it) = ds
        .interaction
        .as_ref()
        .filter(|it| it.label == "Move" || it.label == "Duplicate")
    else {
        return Vec::new();
    };
    let placed = |doc: &Document, id: NodeId| {
        doc.node(id)
            .and_then(|n| n.parent)
            .filter(|p| ds.doc.node(*p).is_some_and(|f| f.layout.is_some()))
    };
    let mut frames: Vec<NodeId> = Vec::new();
    let now = ds.selection.iter().filter_map(|i| placed(&ds.doc, *i));
    let then = it.selection.iter().filter_map(|i| placed(&it.doc, *i));
    for f in now.chain(then) {
        if !frames.contains(&f) {
            frames.push(f);
        }
    }
    frames
}

/// Follow the session's document for one frame: start the glides a layout move
/// began, and make the document drawn this frame.
///
/// Returns whether another frame is needed: a layer still on its way. The
/// canvas draws [`Reflow::shown`] (the live document when there is none) and,
/// while this is true, asks for the next frame.
pub fn step(
    reflow: &mut Reflow,
    session: &Rc<RefCell<Session>>,
    now: Instant,
    motion: Motion,
) -> bool {
    let borrowed = session.borrow();
    let Ok(ds) = borrowed.ds() else {
        *reflow = Reflow::default();
        return false;
    };
    let frames = moved_frames(ds);
    let before = ds.interaction.as_ref().map(|it| it.doc.as_ref());
    reflow.track(
        (ds.uid, ds.page),
        &ds.doc,
        before,
        &frames,
        &ds.selection,
        now,
        motion,
    );
    reflow.build(&ds.doc, now);
    reflow.gliding(now)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use figcraft_engine::Session;
    use serde_json::json;

    use super::*;

    /// The layer a command's result names.
    fn id(v: serde_json::Value) -> NodeId {
        figcraft_engine::params::id_of(&v["id"]).unwrap()
    }

    /// A row of three 50x30 children, 10 apart.
    fn row(s: &mut Session) -> (NodeId, Vec<NodeId>) {
        let f = id(s
            .execute(
                "frame.create",
                &json!({"x": 0, "y": 0, "width": 300, "height": 100}),
            )
            .unwrap());
        let kids: Vec<NodeId> = (0..3)
            .map(|i| {
                id(s.execute(
                    "shape.rectangle",
                    &json!({"x": i * 60, "y": 0, "width": 50, "height": 30, "parent": f}),
                )
                .unwrap())
            })
            .collect();
        s.execute("layout.add", &json!({"ids": [f]})).unwrap();
        s.execute(
            "node.set",
            &json!({"id": f, "props": {"layoutMode": "horizontal", "gap": 10, "padding": 0}}),
        )
        .unwrap();
        (f, kids)
    }

    fn x(doc: &Document, id: NodeId) -> f64 {
        doc.world_bounds(id).unwrap().x0
    }

    /// The row with its first child moved one slot along (the layout places it
    /// after the second).
    fn reordered(s: &mut Session, kids: &[NodeId]) -> Arc<Document> {
        s.execute("arrange.forward", &json!({"ids": [kids[0]]}))
            .unwrap();
        Arc::new(s.doc().unwrap().clone())
    }

    /// Where a layer is on the page (its box's top left).
    fn at(doc: &Document, id: NodeId) -> (f64, f64) {
        let b = doc.world_bounds(id).unwrap();
        (b.x0, b.y0)
    }

    fn near(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6
    }

    // --- the model ----------------------------------------------------------

    #[test]
    fn siblings_glide_from_their_old_slot_and_settle_on_the_layout() {
        let mut s = Session::new();
        let (f, kids) = row(&mut s);
        let before = Arc::new(s.doc().unwrap().clone());
        let after = reordered(&mut s, &kids);
        assert_eq!(
            x(&after, kids[1]),
            0.0,
            "the layout moved the second child into the first slot"
        );
        let t0 = Instant::now();
        let mut r = Reflow::default();
        let of = (1, NodeId(0));
        r.track(of, &before, None, &[f], &[kids[0]], t0, Motion::Animate);
        r.build(&before, t0);
        assert!(r.shown(&before).is_none(), "nothing moved yet");
        r.track(of, &after, None, &[f], &[kids[0]], t0, Motion::Animate);
        r.build(&after, t0);
        let start = r.shown(&after).expect("a glide starts");
        assert_eq!(x(&start, kids[1]), 60.0, "it shows where it was");
        assert_eq!(
            x(&start, kids[0]),
            x(&after, kids[0]),
            "the dragged layer is the layout's"
        );
        assert_eq!(
            x(&start, kids[2]),
            x(&after, kids[2]),
            "a child that kept its slot stays"
        );
        let mid = t0 + Duration::from_secs_f64(GLIDE_SECS / 2.0);
        r.track(of, &after, None, &[f], &[kids[0]], mid, Motion::Animate);
        r.build(&after, mid);
        let half = x(&r.shown(&after).unwrap(), kids[1]);
        assert!(half > 0.0 && half < 30.0, "eased out, past halfway: {half}");
        assert!(r.gliding(mid));
        let end = t0 + Duration::from_secs_f64(GLIDE_SECS);
        r.track(of, &after, None, &[f], &[kids[0]], end, Motion::Animate);
        r.build(&after, end);
        assert!(!r.gliding(end), "the glide settles");
        assert!(
            r.shown(&after).is_none(),
            "the canvas draws the live document again"
        );
    }

    #[test]
    fn a_glide_turned_mid_way_starts_from_where_it_shows() {
        let mut s = Session::new();
        let (f, kids) = row(&mut s);
        let a = Arc::new(s.doc().unwrap().clone());
        let b = reordered(&mut s, &kids);
        let t0 = Instant::now();
        let mut r = Reflow::default();
        let of = (1, NodeId(0));
        r.track(of, &a, None, &[f], &[kids[0]], t0, Motion::Animate);
        r.track(of, &b, None, &[f], &[kids[0]], t0, Motion::Animate);
        let mid = t0 + Duration::from_secs_f64(GLIDE_SECS / 2.0);
        r.build(&b, mid);
        let showing = x(&r.shown(&b).unwrap(), kids[1]);
        // Back the other way: no jump, it turns from where it shows.
        r.track(of, &a, None, &[f], &[kids[0]], mid, Motion::Animate);
        r.build(&a, mid);
        assert!((x(&r.shown(&a).unwrap(), kids[1]) - showing).abs() < 1e-9);
    }

    #[test]
    fn the_start_document_stands_in_for_a_first_sight_and_reduced_motion_snaps() {
        let mut s = Session::new();
        let (f, kids) = row(&mut s);
        let a = Arc::new(s.doc().unwrap().clone());
        let b = reordered(&mut s, &kids);
        let t0 = Instant::now();
        let of = (1, NodeId(0));
        let mut r = Reflow::default();
        r.track(
            of,
            &b,
            Some(a.as_ref()),
            &[f],
            &[kids[0]],
            t0,
            Motion::Animate,
        );
        r.build(&b, t0);
        assert_eq!(
            x(&r.shown(&b).unwrap(), kids[1]),
            60.0,
            "from where the drag found it"
        );
        let mut r = Reflow::default();
        r.track(of, &a, None, &[f], &[kids[0]], t0, Motion::Snap);
        r.track(of, &b, Some(a.as_ref()), &[f], &[kids[0]], t0, Motion::Snap);
        r.build(&b, t0);
        assert!(
            r.shown(&b).is_none() && !r.gliding(t0),
            "reduced motion: no glide"
        );
    }

    #[test]
    fn a_cancelled_drag_glides_back_from_where_the_layers_show() {
        let mut s = Session::new();
        let (f, kids) = row(&mut s);
        let a = Arc::new(s.doc().unwrap().clone());
        let b = reordered(&mut s, &kids);
        let t0 = Instant::now();
        let of = (1, NodeId(0));
        let mut r = Reflow::default();
        r.track(of, &a, None, &[f], &[kids[0]], t0, Motion::Animate);
        r.track(of, &b, None, &[f], &[kids[0]], t0, Motion::Animate);
        let mid = t0 + Duration::from_secs_f64(GLIDE_SECS / 2.0);
        r.build(&b, mid);
        let showing = x(&r.shown(&b).unwrap(), kids[1]);
        // Escape: the document the drag started from again, no drag and nothing skipped.
        r.track(of, &a, None, &[], &[], mid, Motion::Animate);
        r.build(&a, mid);
        let back = r.shown(&a).expect("it glides back");
        assert!(
            (x(&back, kids[1]) - showing).abs() < 1e-9,
            "no jump: {} vs {showing}",
            x(&back, kids[1])
        );
        assert_eq!(
            x(&back, kids[0]),
            x(&a, kids[0]),
            "the dragged layer is where the document has it"
        );
        let end = mid + Duration::from_secs_f64(GLIDE_SECS);
        r.track(of, &a, None, &[], &[], end, Motion::Animate);
        r.build(&a, end);
        assert!(
            !r.gliding(end) && r.shown(&a).is_none(),
            "it settles on the restored layout"
        );
        assert_eq!(x(&a, kids[1]), 60.0);
    }

    #[test]
    fn leaving_a_frame_the_drag_passed_through_glides_its_children_back() {
        let mut s = Session::new();
        let (f, kids) = row(&mut s);
        let a = Arc::new(s.doc().unwrap().clone());
        let b = reordered(&mut s, &kids);
        let t0 = Instant::now();
        let of = (1, NodeId(0));
        let mut r = Reflow::default();
        r.track(of, &a, None, &[f], &[kids[0]], t0, Motion::Animate);
        r.track(of, &b, None, &[f], &[kids[0]], t0, Motion::Animate);
        // Left mid-way: the frame is followed no more and its children go back.
        let mid = t0 + Duration::from_secs_f64(GLIDE_SECS / 2.0);
        r.build(&b, mid);
        let showing = x(&r.shown(&b).unwrap(), kids[1]);
        let mut early = Reflow::default();
        early.track(of, &a, None, &[f], &[kids[0]], t0, Motion::Animate);
        early.track(of, &b, None, &[f], &[kids[0]], t0, Motion::Animate);
        early.track(of, &a, None, &[], &[kids[0]], mid, Motion::Animate);
        early.build(&a, mid);
        assert!(
            (x(&early.shown(&a).unwrap(), kids[1]) - showing).abs() < 1e-9,
            "no jump mid-way"
        );
        // Left once its glide had ended: it glides back from its slot instead of snapping.
        let end = t0 + Duration::from_secs_f64(GLIDE_SECS);
        r.track(of, &b, None, &[f], &[kids[0]], end, Motion::Animate);
        r.track(of, &a, None, &[], &[kids[0]], end, Motion::Animate);
        r.build(&a, end);
        assert_eq!(
            x(&r.shown(&a).expect("it glides back"), kids[1]),
            0.0,
            "from where it showed"
        );
        let later = end + Duration::from_secs_f64(GLIDE_SECS);
        r.track(of, &a, None, &[], &[kids[0]], later, Motion::Animate);
        r.build(&a, later);
        assert!(
            !r.gliding(later) && r.shown(&a).is_none(),
            "it settles on the layout"
        );
    }

    #[test]
    fn an_edit_after_the_drag_has_settled_glides_nothing() {
        let mut s = Session::new();
        let (f, kids) = row(&mut s);
        let a = Arc::new(s.doc().unwrap().clone());
        let b = reordered(&mut s, &kids);
        let t0 = Instant::now();
        let of = (1, NodeId(0));
        let mut r = Reflow::default();
        r.track(of, &a, None, &[f], &[kids[0]], t0, Motion::Animate);
        r.track(of, &b, None, &[f], &[kids[0]], t0, Motion::Animate);
        // The drop: no drag any more, and the glide has ended.
        let end = t0 + Duration::from_secs_f64(GLIDE_SECS);
        r.track(of, &b, None, &[], &[kids[0]], end, Motion::Animate);
        let later = end + Duration::from_secs_f64(GLIDE_SECS);
        r.track(of, &b, None, &[], &[kids[0]], later, Motion::Animate);
        assert!(
            r.at.is_empty() && r.glides.is_empty(),
            "nothing is followed after the drag"
        );
        // Moving the frame from the Design panel moves its children: no glide.
        s.execute("transform.move", &json!({"ids": [f], "dx": 100, "dy": 40}))
            .unwrap();
        let moved = Arc::new(s.doc().unwrap().clone());
        assert_eq!(
            x(&moved, kids[1]),
            100.0,
            "the children moved with the frame"
        );
        r.track(of, &moved, None, &[], &[], later, Motion::Animate);
        r.build(&moved, later);
        assert!(
            !r.gliding(later) && r.shown(&moved).is_none(),
            "an unrelated edit animates nothing"
        );
    }

    #[test]
    fn three_gliding_levels_each_show_where_they_were_and_settle_on_the_layout() {
        let mut s = Session::new();
        // Outer (vertical) holds middle (vertical), which holds a row: a drag through them leaves a
        // layer at the top of outer and of middle and takes the row's first child.
        let frame = |s: &mut Session, parent: Option<NodeId>, w: f64| {
            let mut p = json!({"x": 0, "y": 0, "width": w, "height": 30});
            if let Some(parent) = parent {
                p["parent"] = json!(parent);
            }
            id(s.execute("frame.create", &p).unwrap())
        };
        let outer = frame(&mut s, None, 300.0);
        let middle = frame(&mut s, Some(outer), 250.0);
        let row = frame(&mut s, Some(middle), 200.0);
        let kids: Vec<NodeId> = (0..3)
            .map(|i| {
                id(s.execute(
                    "shape.rectangle",
                    &json!({"x": i * 60, "y": 0, "width": 50, "height": 30, "parent": row}),
                )
                .unwrap())
            })
            .collect();
        for (f, mode) in [
            (row, "horizontal"),
            (middle, "vertical"),
            (outer, "vertical"),
        ] {
            s.execute("layout.add", &json!({"ids": [f]})).unwrap();
            s.execute(
                "node.set",
                &json!({"id": f, "props": {"layoutMode": mode, "gap": 10, "padding": 0}}),
            )
            .unwrap();
        }
        let a = Arc::new(s.doc().unwrap().clone());
        s.execute("edit.delete", &json!({"ids": [kids[0]]}))
            .unwrap();
        for parent in [outer, middle] {
            s.execute(
                "shape.rectangle",
                &json!({"x": 0, "y": 0, "width": 50, "height": 30, "parent": parent, "index": 0}),
            )
            .unwrap();
        }
        let b = Arc::new(s.doc().unwrap().clone());
        let levels = [middle, row, kids[1]];
        for l in levels {
            assert!(
                !near(at(&a, l), at(&b, l)),
                "every level moved: {:?} → {:?}",
                at(&a, l),
                at(&b, l)
            );
        }
        assert!(
            at(&b, kids[1]).0 < at(&a, kids[1]).0,
            "the child moved along the row too"
        );
        let t0 = Instant::now();
        let of = (1, NodeId(0));
        let mut r = Reflow::default();
        let frames = [outer, middle, row];
        r.track(of, &a, None, &frames, &[], t0, Motion::Animate);
        r.track(of, &b, None, &frames, &[], t0, Motion::Animate);
        r.build(&b, t0);
        let start = r.shown(&b).expect("they glide");
        for l in levels.into_iter().chain([kids[2]]) {
            assert!(
                near(at(&start, l), at(&a, l)),
                "it shows where it was: {:?} vs {:?}",
                at(&start, l),
                at(&a, l)
            );
        }
        let mid = t0 + Duration::from_secs_f64(GLIDE_SECS / 2.0);
        r.build(&b, mid);
        let half = r.shown(&b).unwrap();
        let k = ease_out(0.5);
        for l in levels {
            let (was, now) = (at(&a, l), at(&b, l));
            let want = (was.0 + (now.0 - was.0) * k, was.1 + (now.1 - was.1) * k);
            assert!(
                near(at(&half, l), want),
                "on its own way: {:?} vs {want:?}",
                at(&half, l)
            );
        }
        let end = t0 + Duration::from_secs_f64(GLIDE_SECS);
        r.track(of, &b, None, &frames, &[], end, Motion::Animate);
        r.build(&b, end);
        assert!(
            r.shown(&b).is_none() && !r.gliding(end),
            "they settle on the layout"
        );
    }

    #[test]
    fn a_child_of_a_gliding_inner_frame_glides_from_where_it_showed_not_twice_as_far() {
        let mut s = Session::new();
        // A vertical outer frame holding a row: the row's first child is dragged out above it.
        let outer = id(s
            .execute(
                "frame.create",
                &json!({"x": 0, "y": 0, "width": 300, "height": 200}),
            )
            .unwrap());
        let inner = id(s
            .execute(
                "frame.create",
                &json!({"x": 0, "y": 0, "width": 200, "height": 30, "parent": outer}),
            )
            .unwrap());
        let kids: Vec<NodeId> = (0..3)
            .map(|i| {
                id(s.execute(
                    "shape.rectangle",
                    &json!({"x": i * 60, "y": 0, "width": 50, "height": 30, "parent": inner}),
                )
                .unwrap())
            })
            .collect();
        s.execute("layout.add", &json!({"ids": [inner]})).unwrap();
        s.execute(
            "node.set",
            &json!({"id": inner, "props": {"layoutMode": "horizontal", "gap": 10, "padding": 0}}),
        )
        .unwrap();
        s.execute("layout.add", &json!({"ids": [outer]})).unwrap();
        s.execute(
            "node.set",
            &json!({"id": outer, "props": {"layoutMode": "vertical", "gap": 10, "padding": 0}}),
        )
        .unwrap();
        let a = Arc::new(s.doc().unwrap().clone());
        // The drag's preview: the first child leaves the row for the top of the outer frame, so the
        // row moves down and its second child moves left inside it.
        s.execute("edit.delete", &json!({"ids": [kids[0]]}))
            .unwrap();
        let dragged = id(s
            .execute(
                "shape.rectangle",
                &json!({"x": 0, "y": 0, "width": 50, "height": 30, "parent": outer, "index": 0}),
            )
            .unwrap());
        let b = Arc::new(s.doc().unwrap().clone());
        let (was, now) = (at(&a, kids[1]), at(&b, kids[1]));
        assert!(
            now.0 < was.0 && now.1 > was.1,
            "the child moved along the row and down with it: {was:?} → {now:?}"
        );
        assert!(at(&b, inner).1 > at(&a, inner).1, "the row moved down");
        let t0 = Instant::now();
        let of = (1, NodeId(0));
        let mut r = Reflow::default();
        r.track(
            of,
            &a,
            None,
            &[outer, inner],
            &[dragged],
            t0,
            Motion::Animate,
        );
        r.track(
            of,
            &b,
            None,
            &[outer, inner],
            &[dragged],
            t0,
            Motion::Animate,
        );
        r.build(&b, t0);
        let start = r.shown(&b).expect("both glide");
        assert!(
            near(at(&start, inner), at(&a, inner)),
            "the row shows where it was"
        );
        assert!(
            near(at(&start, kids[1]), was),
            "the child shows where it was: {:?} vs {was:?}",
            at(&start, kids[1])
        );
        assert!(
            near(at(&start, kids[2]), at(&a, kids[2])),
            "and so does the last child"
        );
        let mid = t0 + Duration::from_secs_f64(GLIDE_SECS / 2.0);
        r.build(&b, mid);
        let half = at(&r.shown(&b).unwrap(), kids[1]);
        let between = |v: f64, p: f64, q: f64| v > p.min(q) && v < p.max(q);
        assert!(
            between(half.0, was.0, now.0) && between(half.1, was.1, now.1),
            "on its way, not past it: {half:?}"
        );
        let end = t0 + Duration::from_secs_f64(GLIDE_SECS);
        r.track(
            of,
            &b,
            None,
            &[outer, inner],
            &[dragged],
            end,
            Motion::Animate,
        );
        r.build(&b, end);
        assert!(r.shown(&b).is_none(), "it settles on the layout");
    }

    #[test]
    fn another_page_or_a_removed_layer_ends_the_glide() {
        let mut s = Session::new();
        let (f, kids) = row(&mut s);
        let a = Arc::new(s.doc().unwrap().clone());
        let b = reordered(&mut s, &kids);
        let t0 = Instant::now();
        let mut r = Reflow::default();
        r.track(
            (1, NodeId(0)),
            &a,
            None,
            &[f],
            &[kids[0]],
            t0,
            Motion::Animate,
        );
        r.track(
            (1, NodeId(0)),
            &b,
            None,
            &[f],
            &[kids[0]],
            t0,
            Motion::Animate,
        );
        assert!(r.gliding(t0));
        r.track((2, NodeId(0)), &b, None, &[], &[], t0, Motion::Animate);
        assert!(!r.gliding(t0), "another file starts over");
        let mut gone = (*b).clone();
        gone.remove(kids[1]).unwrap();
        let mut r = Reflow::default();
        r.track(
            (1, NodeId(0)),
            &a,
            None,
            &[f],
            &[kids[0]],
            t0,
            Motion::Animate,
        );
        r.track(
            (1, NodeId(0)),
            &b,
            None,
            &[f],
            &[kids[0]],
            t0,
            Motion::Animate,
        );
        r.track(
            (1, NodeId(0)),
            &gone,
            None,
            &[f],
            &[kids[0]],
            t0,
            Motion::Animate,
        );
        let gone = Arc::new(gone);
        r.build(&gone, t0);
        assert!(
            r.shown(&gone).is_none(),
            "nothing glides a layer that is no more"
        );
    }

    // --- the integration ----------------------------------------------------

    #[test]
    fn a_move_follows_the_frame_that_places_the_dragged_layer() {
        let mut s = Session::new();
        let (f, kids) = row(&mut s);
        s.execute("select.set", &json!({"ids": [kids[0]]})).unwrap();
        assert!(
            moved_frames(s.ds().unwrap()).is_empty(),
            "no gesture, no frame to follow"
        );
        s.begin_interaction("Move").unwrap();
        assert_eq!(
            moved_frames(s.ds().unwrap()),
            vec![f],
            "the row a move rearranges"
        );
        s.cancel_interaction().unwrap();
        assert!(
            moved_frames(s.ds().unwrap()).is_empty(),
            "a cancelled move follows nothing"
        );
        s.begin_interaction("Resize").unwrap();
        assert!(
            moved_frames(s.ds().unwrap()).is_empty(),
            "only a move or a duplicate rearranges a layout"
        );
        s.cancel_interaction().unwrap();
    }

    #[test]
    fn a_move_of_a_layer_outside_a_layout_follows_nothing() {
        let mut s = Session::new();
        let free = id(s
            .execute(
                "shape.rectangle",
                &json!({"x": 0, "y": 0, "width": 50, "height": 30}),
            )
            .unwrap());
        s.execute("select.set", &json!({"ids": [free]})).unwrap();
        s.begin_interaction("Move").unwrap();
        assert!(
            moved_frames(s.ds().unwrap()).is_empty(),
            "nothing places a free layer"
        );
    }

    #[test]
    fn step_glides_a_previewed_reorder_and_settles_on_the_document() {
        let mut s = Session::new();
        let (_, kids) = row(&mut s);
        s.execute("select.set", &json!({"ids": [kids[0]]})).unwrap();
        s.begin_interaction("Move").unwrap();
        // The preview the drag makes: the first child goes after the second.
        s.execute("arrange.forward", &json!({"ids": [kids[0]]}))
            .unwrap();
        let session = Rc::new(RefCell::new(s));
        let t0 = Instant::now();
        let mut r = Reflow::default();
        assert!(
            step(&mut r, &session, t0, Motion::Animate),
            "the sibling glides"
        );
        let after = session.borrow().ds().unwrap().doc.clone();
        assert_eq!(
            x(&after, kids[1]),
            0.0,
            "the layout moved the second child into the first slot"
        );
        let shown = r.shown(&after).expect("the glided document is drawn");
        assert_eq!(x(&shown, kids[1]), 60.0, "it shows where it was");
        assert_eq!(
            x(&shown, kids[0]),
            x(&after, kids[0]),
            "the dragged layer is the layout's"
        );
        let end = t0 + Duration::from_secs_f64(GLIDE_SECS);
        assert!(
            !step(&mut r, &session, end, Motion::Animate),
            "the glide settles"
        );
        assert!(
            r.shown(&after).is_none(),
            "the canvas draws the live document again"
        );
    }

    #[test]
    fn reduced_motion_snaps_through_step() {
        let mut s = Session::new();
        let (_, kids) = row(&mut s);
        s.execute("select.set", &json!({"ids": [kids[0]]})).unwrap();
        s.begin_interaction("Move").unwrap();
        s.execute("arrange.forward", &json!({"ids": [kids[0]]}))
            .unwrap();
        let session = Rc::new(RefCell::new(s));
        let now = Instant::now();
        let mut r = Reflow::default();
        assert!(
            !step(&mut r, &session, now, Motion::Snap),
            "reduced motion: nothing glides"
        );
        assert!(!r.gliding(now));
        let after = session.borrow().ds().unwrap().doc.clone();
        assert!(r.shown(&after).is_none());
    }
}
