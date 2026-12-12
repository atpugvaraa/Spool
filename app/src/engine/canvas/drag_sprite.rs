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
//! rounded or rotated clipping frames, and a sprite too large for a texture.
//! None of those apply to a vector ghost, which reads nothing under it and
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

use std::collections::HashSet;

use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::DocState;
use figcraft_geom::Rect;

use super::size_label;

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
                doc.node(*id).is_some()
                    && !doc.ancestors(*id)
                        .iter()
                        .any(|a| selected.contains(a))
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
