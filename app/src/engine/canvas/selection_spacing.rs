//! Selection spacing: the distances between selected layers, drawn on the canvas.
//!
//! Ported from figcraft's `ui-egui/src/canvas/selection_spacing.rs`, which is
//! the specification. The geometry is the engine's: `selection_spacing` groups
//! the selection into tracks (columns for horizontal spacing, rows for
//! vertical) and publishes each axis's tracks and their uniform gap. This
//! layer turns that into screen-space handles, and draws them.
//!
//! # What is measured
//!
//! A handle sits in the gap between two neighbouring tracks, at the middle of
//! the gap along the axis and at the middle of the cross-axis overlap of the
//! layers on either side. Its value is the gap between the tracks' bounds, in
//! page units: the distance a drag would set.
//!
//! A handle is left out where the cross-axis overlap is too short on screen
//! (zoomed out, or small layers): it would cover the layers and take presses
//! meant for them. The grip shrinks with that overlap ([`grip_scale`]): full
//! size from 48 screen pixels, down to half size, hidden below 24.
//!
//! # When it shows
//!
//! [`available`] is figcraft's `available`: the Design tab is open with no
//! picker over the canvas, the Move tool is active and not busy, and no text
//! or vector is being edited. The layer is told the Design-tab part by the
//! canvas (`active` on the layer, once it is drawn).
//!
//! # What is not here
//!
//! The reference file also draws the smart selection's reorder rings and runs
//! the reorder drag. That is a separate slice (`selection_reorder`), not
//! spacing, and is not ported here.

use figcraft_doc::Document;
use figcraft_engine::selection_spacing::Axis;
use figcraft_engine::{Session, ToolId, ViewState};
use figcraft_geom::Rect;
use gpui::{point, px, size, Bounds, Pixels, Point as GPoint};

use super::{page_to_screen, Viewport};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The cross-axis extent, in screen pixels, below which a grip is hidden.
const GRIP_HIDE_BELOW: f32 = 24.0;

/// The cross-axis extent, in screen pixels, from which a grip is full size.
const GRIP_FULL_FROM: f32 = 48.0;

/// The hit size of a handle across its axis, at full size: figcraft's
/// `vec2(24.0, 10.0)` turned with the axis.
const HIT_LONG: f32 = 24.0;
const HIT_SHORT: f32 = 10.0;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// The size of a spacing grip (1 = full) beside layers `extent` screen pixels
/// across, or `None` where that is too small to show one: full size from
/// [`GRIP_FULL_FROM`], down to half size, hidden below [`GRIP_HIDE_BELOW`].
///
/// figcraft's `handles::grip_scale`, shared there with the auto-layout padding
/// grips; Spool's handles layer has no grip of its own yet, so the rule lives
/// here until a second caller needs it.
pub fn grip_scale(extent: f32) -> Option<f32> {
    (extent >= GRIP_HIDE_BELOW).then(|| (extent / GRIP_FULL_FROM).clamp(0.5, 1.0))
}

/// One spacing handle, in screen space.
#[derive(Clone, Debug, PartialEq)]
pub struct SpacingHandle {
    /// The gap the handle sits in, in page units: the value a drag sets.
    pub value: f64,
    /// Where the handle is drawn, in window pixels.
    pub center: GPoint<f32>,
    /// What a press must land in to grab it, in window pixels.
    pub hit: Bounds<Pixels>,
    /// The grip's size (1 = full), from the cross-axis extent on screen.
    pub scale: f32,
    /// Whether the axis is vertical (a column gap) rather than horizontal.
    pub vertical: bool,
}

/// The union of the world bounds of `ids`, or `None` when none has any.
fn bounds(doc: &Document, ids: &[figcraft_doc::NodeId]) -> Option<Rect> {
    ids.iter()
        .filter_map(|id| doc.world_bounds(*id))
        .reduce(|a, b| a.union(b))
}

/// The spacing handles of one axis, in screen space.
///
/// One handle per pair of neighbouring tracks, and per cross-axis overlap of
/// their layers: the same sweep as the reference, so a large column beside a
/// small one gets one handle per row rather than one per object pair. Empty
/// when the zoom is not a positive finite number (no screen geometry).
pub fn handles(
    doc: &Document,
    axis: &Axis,
    view: &ViewState,
    viewport: Viewport,
) -> Vec<SpacingHandle> {
    if !(view.zoom.is_finite() && view.zoom > 0.0) {
        return Vec::new();
    }
    let zoom = view.zoom;
    let cross = |b: Rect| {
        if axis.vertical {
            (b.x0, b.x1)
        } else {
            (b.y0, b.y1)
        }
    };
    let mut out = Vec::new();
    for pair in axis.tracks.windows(2) {
        let [a, b] = pair else { continue };
        let (Some(ab), Some(bb)) = (bounds(doc, &a.ids), bounds(doc, &b.ids)) else {
            continue;
        };
        let gap = axis.start(bb) - axis.end(ab);
        let middle = (axis.start(bb) + axis.end(ab)) * 0.5;
        // Intersect neighbouring tracks' cross-axis spans in a sweep: one
        // handle per row/cell, without comparing every object in a large
        // column to every object in the next one.
        let mut aa: Vec<_> = a
            .ids
            .iter()
            .filter_map(|id| doc.world_bounds(*id))
            .map(cross)
            .collect();
        let mut bs: Vec<_> = b
            .ids
            .iter()
            .filter_map(|id| doc.world_bounds(*id))
            .map(cross)
            .collect();
        aa.sort_by(|a, b| a.0.total_cmp(&b.0));
        bs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (mut i, mut j) = (0, 0);
        while let (Some(a), Some(b)) = (aa.get(i), bs.get(j)) {
            let (lo, hi) = (a.0.max(b.0), a.1.min(b.1));
            if hi > lo {
                if let Some(scale) = grip_scale(((hi - lo) * zoom) as f32) {
                    let c = (lo + hi) * 0.5;
                    let center = if axis.vertical {
                        page_to_screen(view, viewport, c, middle)
                    } else {
                        page_to_screen(view, viewport, middle, c)
                    };
                    let (w, h) = if axis.vertical {
                        (HIT_LONG, HIT_SHORT)
                    } else {
                        (HIT_SHORT, HIT_LONG)
                    };
                    out.push(SpacingHandle {
                        value: gap,
                        center,
                        hit: Bounds::centered_at(
                            point(px(center.x), px(center.y)),
                            size(px(w * scale), px(h * scale)),
                        ),
                        scale,
                        vertical: axis.vertical,
                    });
                }
            }
            if a.1 <= b.1 {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out
}

/// Whether the spacing handles may show or take a press.
///
/// `design` is the caller's answer for figcraft's `right_tab == Design &&
/// picker.is_none()`: the canvas does not know the Inspector's tab or the
/// colour picker, so it is passed in ([`SelectionSpacingLayer::active`]).
/// The rest is read here: the Move tool, no gesture under way, and no text or
/// vector being edited.
pub fn available(session: &Session, design: bool) -> bool {
    design
        && session.tool.tool == ToolId::Move
        && !session.tool.busy()
        && session
            .ds()
            .is_ok_and(|d| d.text_edit.is_none() && d.vector_edit.is_none())
}

/// A number as the canvas labels it: figcraft's `widgets::fmt_num`, word for
/// word. Rounded to two decimals, an integer without a decimal point, and a
/// value that is not finite as no text at all.
pub fn fmt_num(v: f64) -> String {
    if !v.is_finite() {
        return String::new();
    }
    let r = (v * 100.0).round() / 100.0;
    if (r - r.round()).abs() < 1e-9 {
        format!("{}", r.round() as i64)
    } else {
        format!("{r}")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;

    /// A document with two `w × h` rectangles side by side, `gap` apart, on
    /// one row: `(doc, [left, right])`.
    fn two_columns(w: f64, h: f64, gap: f64) -> (Document, [figcraft_doc::NodeId; 2]) {
        let mut doc = Document::new("spacing-test");
        let page = doc.first_page().expect("a new document has a page");
        let left = doc
            .create(page, NodeKind::Rectangle, "Left", 0.0, 0.0, w, h)
            .expect("a rectangle can be created on a page");
        let right = doc
            .create(page, NodeKind::Rectangle, "Right", w + gap, 0.0, w, h)
            .expect("a rectangle can be created on a page");
        (doc, [left, right])
    }

    fn horizontal_axis(doc: &Document, ids: &[figcraft_doc::NodeId]) -> Axis {
        figcraft_engine::selection_spacing::selection_spacing(doc, ids)
            .horizontal
            .expect("two columns on one row")
    }

    #[test]
    fn a_grip_shrinks_with_its_space_then_hides() {
        assert_eq!(grip_scale(23.9), None, "too small to show");
        assert_eq!(grip_scale(24.0), Some(0.5), "half size at the threshold");
        assert_eq!(grip_scale(36.0), Some(0.75));
        assert_eq!(grip_scale(48.0), Some(1.0), "full size from here");
        assert_eq!(grip_scale(400.0), Some(1.0), "never larger than full");
    }

    #[test]
    fn the_gap_between_two_columns_is_one_handle() {
        let (doc, [a, b]) = two_columns(50.0, 50.0, 50.0);
        let axis = horizontal_axis(&doc, &[a, b]);
        let view = ViewState::default();
        let out = handles(&doc, &axis, &view, Viewport::empty());
        assert_eq!(out.len(), 1, "one gap, one handle");
        let h = &out[0];
        assert_eq!(h.value, 50.0, "the gap a drag would set");
        assert!(!h.vertical, "a column gap");
        assert_eq!(h.scale, 1.0, "50px of overlap is full size");
        // The camera's own offset is not this test's business: pin the handle
        // to the middle of the gap, not to an absolute screen coordinate.
        let at = |x: f64, y: f64| page_to_screen(&view, Viewport::empty(), x, y);
        assert_eq!(
            h.center.x,
            (at(50.0, 0.0).x + at(100.0, 0.0).x) / 2.0,
            "halfway between the facing edges"
        );
        assert_eq!(h.center.y, at(0.0, 25.0).y, "middle of the shared row");
    }

    #[test]
    fn a_short_overlap_shrinks_the_grip_and_a_shorter_one_hides_it() {
        let (doc, [a, b]) = two_columns(50.0, 30.0, 20.0);
        let axis = horizontal_axis(&doc, &[a, b]);
        let out = handles(&doc, &axis, &ViewState::default(), Viewport::empty());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].scale, 30.0 / 48.0, "30px of overlap");

        let (doc, [a, b]) = two_columns(50.0, 20.0, 20.0);
        let axis = horizontal_axis(&doc, &[a, b]);
        let out = handles(&doc, &axis, &ViewState::default(), Viewport::empty());
        assert!(
            out.is_empty(),
            "below 24px the handle would cover the layers"
        );
    }

    #[test]
    fn no_zoom_means_no_screen_geometry() {
        let (doc, [a, b]) = two_columns(50.0, 50.0, 50.0);
        let axis = horizontal_axis(&doc, &[a, b]);
        let mut view = ViewState::default();
        view.zoom = 0.0;
        assert!(handles(&doc, &axis, &view, Viewport::empty()).is_empty());
        view.zoom = f64::NAN;
        assert!(handles(&doc, &axis, &view, Viewport::empty()).is_empty());
    }

    #[test]
    fn spacing_needs_the_design_tab_and_the_move_tool() {
        let session = Session::new();
        assert!(!available(&session, false), "not the Design tab");
        assert!(available(&session, true), "Move tool, nothing open");
    }

    #[test]
    fn numbers_are_labeled_like_figcraft() {
        assert_eq!(fmt_num(2.0), "2");
        assert_eq!(fmt_num(1.234), "1.23");
        assert_eq!(fmt_num(f64::NAN), "", "not finite, no text at all");
    }
}
