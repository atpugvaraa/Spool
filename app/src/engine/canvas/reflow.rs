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
