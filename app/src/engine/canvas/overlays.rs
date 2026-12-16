//! Canvas overlays: the overlay pieces the canvas's inline painter does not draw.
//!
//! Ported from figcraft's `ui-egui/src/canvas/overlays.rs`, which is the
//! specification. The canvas already paints most of `overlays()` inline
//! ([`super::EngineCanvas::paint_overlays`], over [`super::Overlays`]); this
//! module owns the rest:
//!
//! - **nested layout grids.** [`grid_frames`] walks the boards' subtrees for
//!   every visible layer with layout grids, parents before children, skipping a
//!   hidden branch and not entering a section (its children are boards of their
//!   own).
//! - **dimension labels that name a sizing mode.** [`dimensions_label`] writes
//!   "Hug × 48" or "Fill × 48" for a hugging auto layout frame or a child of one
//!   instead of the number, and keeps "40 × 48" everywhere else.
//! - **the caret's colour.** [`caret_fill`] is the solid colour of the fill the
//!   next typed character gets, opaque; [`caret_fallback`] is the black or white
//!   that reads on the surface under the text when the fill is not a solid.
//! - **constraint guides.** [`constraint_lines`] draws how a selected layer is
//!   pinned inside its parent frame, and marks a centred axis through the
//!   layer's middle.
//! - **the Variable width tool.** [`width_overlay`] draws each width point with
//!   its two handles and a faint preview where a drag would add one.
//! - **the placement crosshair.** [`crosshair_overlay`] is where Enter puts the
//!   next shape or frame.
//! - **the width-only edge handle.** [`edge_handle`] is the bar on a code
//!   block's or tape's edge, which resizes its one dimension.
//! - **[`pieces`]**: a held marker stroke turned arrow draws its head apart
//!   from its shaft, at the indexes the engine publishes.
//!
//! # What is not here
//!
//! Layout-grid *clipping* to the frames around them (the reference's
//! `clip_areas`) belongs to `grid_clip`, whose slice is in progress; the same
//! goes for the band mesh. The prototype connections and the frame Dev Mode
//! badge are documented as unported in `canvas.rs`, and the selection's moved
//! geometry cache lives in the reference's `selection_cache`.
//!
//! # Mounting
//!
//! The painting functions take the canvas's own [`super::Overlays`], so a
//! caller wraps nothing and duplicates no primitive:
//!
//! ```ignore
//! overlays::constraint_lines(ov, doc, &s.selection);
//! overlays::width_overlay(ov, doc, ve, s.overlay.width_hover, s.view.zoom);
//! overlays::crosshair_overlay(ov, session.crosshair().filter(|_| session.tool.tool.draws_shape()));
//! overlays::edge_handle(ov, q[1], q[2], col);
//! ```
//!
//! Every coordinate in the painting functions is a page coordinate, as in the
//! rest of the canvas; [`super::Overlays`] projects them.

use figcraft_doc::{Document, HConstraint, Node, NodeId, NodeKind, Sizing, VConstraint, WidthSide};
use figcraft_engine::vectoredit::{width_handles, width_preview, VectorEdit, WHit, WidthHandle};
use figcraft_geom::Point;
use gpui::{px, Hsla, PathBuilder, Point as GPoint};

use super::{fmt, page_to_screen, Overlays, Palette, LINE_PX};

// ---------------------------------------------------------------------------
// Pure geometry and text
// ---------------------------------------------------------------------------

/// The layers whose layout grids draw: those of `boards` with grids and every
/// visible layer with grids inside them, nested at any depth, parents before
/// their children so a child's grid draws over its parent's.
///
/// A section's children are boards of their own, so a section is not entered;
/// a hidden layer hides its whole branch. The depth cap keeps a malformed
/// document (a cycle) from looping forever.
pub fn grid_frames(doc: &Document, boards: &[NodeId]) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<(NodeId, usize)> = boards.iter().rev().map(|b| (*b, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        let Some(n) = doc.node(id) else { continue };
        if !n.visible {
            continue;
        }
        if !n.grids.is_empty() {
            out.push(id);
        }
        if !matches!(n.kind, NodeKind::Section { .. }) && depth < 256 {
            stack.extend(n.children.iter().rev().map(|c| (*c, depth + 1)));
        }
    }
    out
}

/// "W × H" under the selection; one selected auto layout frame or child of one
/// that hugs or fills on an axis names that mode there instead of the number
/// ("Fill × 48"). Text outside auto layout keeps its numbers.
///
/// A child in its parent's flow hugs or fills; an auto layout frame hugs its
/// contents wherever it is. An absolute child, or a layer moved out of the flow
/// with its Fill kept, has no Fill there.
pub fn dimensions_label(doc: &Document, sel: &[NodeId], w: f64, h: f64) -> String {
    let sizing = match sel {
        [id] => doc.node(*id).and_then(|n| {
            let in_flow = !n.child_layout.absolute
                && n.parent
                    .and_then(|p| doc.node(p))
                    .is_some_and(|p| p.layout.is_some());
            let shown = |s: Sizing| {
                if s == Sizing::Fill && !in_flow {
                    Sizing::Fixed
                } else {
                    s
                }
            };
            (in_flow || n.layout.is_some()).then(|| {
                (
                    shown(n.child_layout.sizing_h),
                    shown(n.child_layout.sizing_v),
                )
            })
        }),
        _ => None,
    };
    let axis = |v: f64, s: Option<Sizing>| match s {
        Some(s @ (Sizing::Hug | Sizing::Fill)) => s.label().to_owned(),
        _ => fmt(v),
    };
    format!(
        "{} × {}",
        axis(w, sizing.map(|s| s.0)),
        axis(h, sizing.map(|s| s.1))
    )
}

/// The solid colour of the fill the next typed character gets (the character
/// before the caret, the first one's at 0, the base style for an empty text):
/// the style's own fills when it has them, else the layer's.
///
/// `None` when the topmost visible paint is not a solid (gradient, image, no
/// visible fill), so the caller uses [`caret_fallback`]. Opaque on purpose:
/// Figma's caret is one colour, and the fill's and paint's opacity are not part
/// of it.
pub fn caret_fill(n: &Node, caret: usize) -> Option<figcraft_doc::color::Color> {
    use figcraft_doc::color::PaintKind;
    let t = n.kind.text()?;
    let style = t.style_at(caret.saturating_sub(1));
    let paints = style.fills.as_ref().unwrap_or(&n.fills);
    paints
        .iter()
        .rev()
        .find(|p| p.visible)
        .and_then(|p| match &p.kind {
            PaintKind::Solid { color } => Some(color.with_alpha(1.0)),
            _ => None,
        })
}

/// The caret of a text without a solid fill (a gradient, an image, no visible
/// fill): black on a light surface, white on a dark one.
///
/// The surface is the nearest layer around the text whose topmost visible fill
/// is a solid at least half opaque as drawn (its colour's alpha times its
/// paint's opacity times its own and its containers' layer opacity), else the
/// page; a layer whose top fill is a gradient or an image is passed over. Not
/// the interface's text colour, which is white in the dark theme and vanishes
/// on the default light page.
pub fn caret_fallback(doc: &Document, id: NodeId) -> Hsla {
    let chain = doc.ancestors(id);
    // Each layer's opacity as drawn: its own times every container's above it.
    let drawn: Vec<f32> = {
        let mut acc = 1.0f32;
        let mut out: Vec<f32> = chain
            .iter()
            .rev()
            .map(|a| {
                acc *= doc.node(*a).map_or(1.0, |n| {
                    if n.opacity.is_finite() {
                        n.opacity.clamp(0.0, 1.0)
                    } else {
                        1.0
                    }
                });
                acc
            })
            .collect();
        out.reverse();
        out
    };
    let under = chain.iter().zip(drawn).find_map(|(a, alpha)| {
        use figcraft_doc::color::PaintKind;
        let n = doc.node(*a)?;
        match &n.kind {
            NodeKind::Page { background, .. } => Some(*background),
            _ => n
                .fills
                .iter()
                .rev()
                .find(|p| p.visible)
                .and_then(|p| match &p.kind {
                    PaintKind::Solid { color } if color.a * p.opacity * alpha >= 0.5 => {
                        Some(*color)
                    }
                    _ => None,
                }),
        }
    });
    if under.is_some_and(|c| c.is_dark()) {
        super::hsla(0xffffff)
    } else {
        super::hsla(0x000000)
    }
}

/// `pts` cut where each later piece starts (`breaks`, indices into it,
/// ascending): a held marker stroke turned arrow draws its head apart from its
/// shaft.
pub fn pieces<'a>(
    pts: &'a [GPoint<f32>],
    breaks: &[usize],
) -> impl Iterator<Item = &'a [GPoint<f32>]> {
    let mut cuts: Vec<usize> = breaks
        .iter()
        .copied()
        .filter(|b| *b > 0 && *b < pts.len())
        .collect();
    cuts.dedup();
    let starts = std::iter::once(0).chain(cuts.clone());
    let ends = cuts.into_iter().chain(std::iter::once(pts.len()));
    starts
        .zip(ends)
        .filter(|(a, b)| a < b)
        .map(move |(a, b)| &pts[a..b])
}

// ---------------------------------------------------------------------------
// Painting
// ---------------------------------------------------------------------------

/// A screen point of page point `p`, read through the painter's camera.
fn screen(ov: &Overlays<'_>, p: Point) -> GPoint<f32> {
    page_to_screen(&ov.view, ov.viewport, p.x, p.y)
}

/// A circle's outline: GPUI's path builder has no circle, so two half arcs,
/// the same pair the canvas's dots are made of.
fn circle_ring(ov: &mut Overlays<'_>, at: GPoint<f32>, radius: f32, width: f32, color: Hsla) {
    if !(radius > 0.0) || !radius.is_finite() {
        return;
    }
    let mut path = PathBuilder::stroke(px(width));
    super::circle_path(&mut path, px(at.x), px(at.y), px(radius));
    if let Ok(p) = path.build() {
        ov.window.paint_path(p, color);
    }
}

/// Blue dashed guides showing how a selected layer is pinned within its parent
/// frame, and a short solid mark at the layer's centre when it is centred on an
/// axis.
///
/// A left constraint draws a horizontal line from the layer's left-edge
/// midpoint to the frame's left edge; right, top and bottom likewise. A centre
/// constraint draws a short bar through the layer's middle: a horizontal one, a
/// vertical one, or both (a cross). Auto layout frames ignore constraints, so
/// no guides are drawn there, except for a layer that ignores the auto layout
/// (absolute position).
pub(super) fn constraint_lines(ov: &mut Overlays<'_>, doc: &Document, sel: &[NodeId]) {
    let accent = ov.pal.accent;
    for &id in sel {
        let Some(n) = doc.node(id) else { continue };
        // Constraints bind a layer only to a frame it sits inside: one without
        // auto layout, or one whose auto layout the layer ignores (absolute
        // position).
        let Some(parent_id) = n.parent else { continue };
        let Some(parent) = doc.node(parent_id) else {
            continue;
        };
        if !parent.kind.is_frame_like() || (parent.layout.is_some() && !n.child_layout.absolute) {
            continue;
        }
        let nw = doc.world_transform(id);
        let pw = doc.world_transform(parent_id);
        let (nw_w, nw_h) = (n.width, n.height);
        let (pw_w, pw_h) = (parent.width, parent.height);
        // The layer's edge midpoints and centre on screen.
        let n_left = screen(ov, nw * Point::new(0.0, nw_h / 2.0));
        let n_right = screen(ov, nw * Point::new(nw_w, nw_h / 2.0));
        let n_top = screen(ov, nw * Point::new(nw_w / 2.0, 0.0));
        let n_bottom = screen(ov, nw * Point::new(nw_w / 2.0, nw_h));
        let n_c = screen(ov, nw * Point::new(nw_w / 2.0, nw_h / 2.0));
        // The frame's edges on screen (axis-aligned approximation).
        let p_left = screen(ov, pw * Point::new(0.0, 0.0)).x;
        let p_right = screen(ov, pw * Point::new(pw_w, 0.0)).x;
        let p_top = screen(ov, pw * Point::new(0.0, 0.0)).y;
        let p_bottom = screen(ov, pw * Point::new(0.0, pw_h)).y;
        let mut line = |a: GPoint<f32>, b: GPoint<f32>| {
            ov.dashed_poly(&[a, b], LINE_PX, accent);
        };
        match n.constraints.horizontal {
            HConstraint::Left => line(n_left, gpui::point(p_left, n_left.y)),
            HConstraint::Right => line(n_right, gpui::point(p_right, n_right.y)),
            HConstraint::LeftRight => {
                line(n_left, gpui::point(p_left, n_left.y));
                line(n_right, gpui::point(p_right, n_right.y));
            }
            HConstraint::Center | HConstraint::Scale => {}
        }
        match n.constraints.vertical {
            VConstraint::Top => line(n_top, gpui::point(n_top.x, p_top)),
            VConstraint::Bottom => line(n_bottom, gpui::point(n_bottom.x, p_bottom)),
            VConstraint::TopBottom => {
                line(n_top, gpui::point(n_top.x, p_top));
                line(n_bottom, gpui::point(n_bottom.x, p_bottom));
            }
            VConstraint::Center | VConstraint::Scale => {}
        }
        // A centred axis marks the layer itself with a short bar through its
        // middle (a cross when both axes are centred), rather than a guide
        // reaching the frame's centre.
        let hc = matches!(n.constraints.horizontal, HConstraint::Center);
        let vc = matches!(n.constraints.vertical, VConstraint::Center);
        if hc {
            ov.line(
                gpui::point(n_c.x - 8.0, n_c.y),
                gpui::point(n_c.x + 8.0, n_c.y),
                LINE_PX,
                accent,
            );
        }
        if vc {
            ov.line(
                gpui::point(n_c.x, n_c.y - 8.0),
                gpui::point(n_c.x, n_c.y + 8.0),
                LINE_PX,
                accent,
            );
        }
    }
}

/// How a width handle is drawn: the real points, or the faint preview where a
/// drag would add one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WidthDraw {
    Solid,
    Ghost,
}

/// One width point: the bar across the stroke to its two handles, the handles
/// themselves (the hovered one larger) and the point (filled when selected).
fn width_handle(
    ov: &mut Overlays<'_>,
    h: &WidthHandle,
    hover: Option<WHit>,
    selected: Option<usize>,
    draw: WidthDraw,
) {
    let accent = ov.pal.accent;
    let white = ov.pal.white;
    let ghost = draw == WidthDraw::Ghost;
    let (c, a, b) = (ov.at2(h.at), ov.at2(h.sides[0]), ov.at2(h.sides[1]));
    let col = if ghost { accent.alpha(0.5) } else { accent };
    // A light halo under the bar, so it reads on any fill.
    ov.line(a, b, 3.0, white.alpha(160.0 / 255.0));
    ov.line(a, b, LINE_PX, col);
    for (e, side) in [(a, WidthSide::Right), (b, WidthSide::Left)] {
        let grab = !ghost
            && hover
                == Some(WHit::Handle {
                    index: h.index,
                    side,
                });
        let r = if grab { 4.5 } else { 3.5 };
        ov.dot(e, r, white, Some(col));
    }
    let on = !ghost && selected == Some(h.index);
    let hovered = !ghost && hover == Some(WHit::Point { index: h.index });
    let r = if hovered { 5.0 } else { 4.0 };
    ov.dot(c, r, if on { accent } else { white }, Some(col));
}

/// Variable width tool: each width point on the path with a bar across the
/// stroke to its two width handles (the selected point filled), and a faint
/// preview where a drag would add one.
pub(super) fn width_overlay(
    ov: &mut Overlays<'_>,
    doc: &Document,
    ve: &VectorEdit,
    hover: Option<WHit>,
    zoom: f64,
) {
    for h in width_handles(doc, ve, zoom) {
        width_handle(ov, &h, hover, ve.width_point, WidthDraw::Solid);
    }
    if let Some(WHit::Path { t, .. }) = hover {
        for h in width_preview(doc, ve, t, zoom) {
            width_handle(ov, &h, hover, ve.width_point, WidthDraw::Ghost);
        }
    }
}

/// The attach points of the object under the pointer, while the Connector tool is in hand:
/// side middles and the page's x, y. The nearest one is a wider, filled ring.
pub(super) fn attach_points(ov: &mut Overlays<'_>, points: &[([f64; 2], bool)]) {
    let col = ov.pal.accent;
    for ([x, y], on) in points {
        let at = ov.at(*x, *y);
        let (radius, fill) = if *on {
            (7.0, Palette::fade(col, 0.25))
        } else {
            (4.0, ov.pal.white)
        };
        ov.dot(at, radius, fill, Some(col));
    }
}

/// The placement crosshair the arrows showed and moved: where Enter puts the
/// next shape or frame.
pub(super) fn crosshair_overlay(ov: &mut Overlays<'_>, at: Option<Point>) {
    let Some(p) = at else { return };
    let c = ov.at(p.x, p.y);
    let col = ov.pal.accent;
    for d in [gpui::point(1.0, 0.0), gpui::point(0.0, 1.0)] {
        ov.line(
            gpui::point(c.x - d.x * 12.0, c.y - d.y * 12.0),
            gpui::point(c.x - d.x * 3.0, c.y - d.y * 3.0),
            1.5,
            col,
        );
        ov.line(
            gpui::point(c.x + d.x * 3.0, c.y + d.y * 3.0),
            gpui::point(c.x + d.x * 12.0, c.y + d.y * 12.0),
            1.5,
            col,
        );
    }
    circle_ring(ov, c, 3.0, 1.5, col);
}

/// A handle on the middle of the box edge from `a` to `b` on screen: a white
/// bar along it, in `col`.
pub(super) fn edge_handle(ov: &mut Overlays<'_>, a: GPoint<f32>, b: GPoint<f32>, col: Hsla) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = (dx * dx + dy * dy).sqrt();
    if length <= f32::EPSILON {
        return;
    }
    let (ux, uy) = (dx / length, dy / length);
    let (along_x, along_y) = (ux * 9.0, uy * 9.0);
    let (normal_x, normal_y) = (-uy * 3.0, ux * 3.0);
    let c = gpui::point((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    let pts = [
        gpui::point(c.x - along_x - normal_x, c.y - along_y - normal_y),
        gpui::point(c.x + along_x - normal_x, c.y + along_y - normal_y),
        gpui::point(c.x + along_x + normal_x, c.y + along_y + normal_y),
        gpui::point(c.x - along_x + normal_x, c.y - along_y + normal_y),
    ];
    let white = ov.pal.white;
    ov.fill_poly(&pts, white);
    ov.stroke_poly(&pts, LINE_PX, col, true);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::color::{Color, Paint};
    use figcraft_doc::{LayoutGrid, TextData};
    use figcraft_engine::Session;
    use gpui::point;
    use serde_json::json;

    fn hex(s: &str) -> Color {
        Color::from_hex(s).expect("a test colour is valid hex")
    }

    fn text(chars: &str, fills: Vec<Paint>) -> Node {
        let mut n = Node::new(
            NodeId(1),
            NodeKind::Text(
                TextData {
                    characters: chars.into(),
                    ..TextData::default()
                }
                .into(),
            ),
            "Text",
            100.0,
            20.0,
        );
        n.fills = fills;
        n
    }

    // --- pieces ------------------------------------------------------------

    #[test]
    fn breaks_cut_a_stroke_into_pieces() {
        let pts: Vec<GPoint<f32>> = (0..6).map(|i| point(i as f32, 0.0)).collect();
        let pieces: Vec<&[GPoint<f32>]> = pieces(&pts, &[2, 4]).collect();
        assert_eq!(pieces.len(), 3);
        assert_eq!(pieces[0].len(), 2);
        assert_eq!(pieces[1].len(), 2);
        assert_eq!(pieces[2].len(), 2);
        assert_eq!(pieces[2][1], point(5.0, 0.0));
    }

    #[test]
    fn breaks_outside_the_stroke_and_repeats_are_ignored() {
        let pts: Vec<GPoint<f32>> = (0..4).map(|i| point(i as f32, 0.0)).collect();
        // 0 and 4 are not cuts (they would make an empty piece), and 2 repeats.
        let pieces: Vec<&[GPoint<f32>]> = pieces(&pts, &[0, 2, 2, 4]).collect();
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].len(), 2);
        assert_eq!(pieces[1].len(), 2);
    }

    // --- grid frames -------------------------------------------------------

    #[test]
    fn nested_grids_come_parents_first_and_a_hidden_branch_is_skipped() {
        let mut doc = Document::new("grid-frames");
        let page = doc.first_page().expect("a new document has a page");
        let frame = doc
            .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 200.0, 200.0)
            .expect("a frame can be created");
        let nested = doc
            .create(frame, NodeKind::Frame, "Nested", 10.0, 10.0, 50.0, 50.0)
            .expect("a frame can be nested");
        let hidden = doc
            .create(frame, NodeKind::Frame, "Hidden", 10.0, 10.0, 20.0, 20.0)
            .expect("a frame can be nested");
        let section = doc
            .create(
                page,
                NodeKind::Section {
                    contents_hidden: false,
                },
                "Section",
                0.0,
                0.0,
                100.0,
                100.0,
            )
            .expect("a section can be created");
        let inside_section = doc
            .create(section, NodeKind::Frame, "Inside", 0.0, 0.0, 10.0, 10.0)
            .expect("a frame can sit in a section");
        for id in [frame, nested, hidden, inside_section] {
            doc.node_mut(id)
                .expect("the layer is there")
                .grids
                .push(LayoutGrid::default());
        }
        doc.node_mut(hidden).expect("the layer is there").visible = false;

        let boards = super::super::boards(&doc, page);
        let frames = grid_frames(&doc, &boards);
        assert!(frames.contains(&frame));
        assert!(frames.contains(&nested));
        assert!(!frames.contains(&hidden), "a hidden branch is skipped");
        assert!(
            frames.contains(&inside_section),
            "a section's children are boards of their own"
        );
        let parent = frames.iter().position(|f| *f == frame);
        let child = frames.iter().position(|f| *f == nested);
        assert!(parent < child, "a parent's grid draws before its child's");
    }

    // --- dimensions label --------------------------------------------------

    fn id(v: serde_json::Value) -> NodeId {
        figcraft_engine::params::id_of(&v["id"]).expect("a command returns an id")
    }

    #[test]
    fn hug_and_fill_axes_name_their_mode() {
        let mut s = Session::new();
        let f = id(s
            .execute(
                "frame.create",
                &json!({"x": 0, "y": 0, "width": 200, "height": 100}),
            )
            .expect("a frame can be created"));
        s.execute(
            "node.set",
            &json!({"id": f, "props": {"layout": "horizontal", "sizingH": "hug", "sizingV": "hug"}}),
        )
        .expect("the frame can be an auto layout");
        let a = id(s
            .execute(
                "shape.rectangle",
                &json!({"parent": f, "x": 0, "y": 0, "width": 40, "height": 48}),
            )
            .expect("a rectangle can be created"));
        let plain = id(s
            .execute(
                "shape.rectangle",
                &json!({"x": 400, "y": 0, "width": 40, "height": 48}),
            )
            .expect("a rectangle can be created"));
        let doc = s.doc().expect("the session has a document");
        assert_eq!(dimensions_label(doc, &[f], 40.0, 48.0), "Hug × Hug");
        s.execute("node.set", &json!({"id": a, "props": {"sizingH": "fill"}}))
            .expect("a child can fill");
        let doc = s.doc().expect("the session has a document");
        assert_eq!(dimensions_label(doc, &[a], 40.0, 48.0), "Fill × 48");
        assert_eq!(dimensions_label(doc, &[plain], 40.0, 48.0), "40 × 48");
        assert_eq!(dimensions_label(doc, &[a, plain], 40.0, 48.0), "40 × 48");
        // Taken out of the flow, the child keeps its numbers.
        s.execute("node.set", &json!({"id": a, "props": {"absolute": true}}))
            .expect("a child can be absolute");
        let doc = s.doc().expect("the session has a document");
        assert_eq!(dimensions_label(doc, &[a], 40.0, 48.0), "40 × 48");
        // An auto layout frame on the page with a Fill kept from an earlier
        // parent: the Fill no longer applies.
        let mut stale = doc.clone();
        stale
            .node_mut(f)
            .expect("the frame is there")
            .child_layout
            .sizing_h = Sizing::Fill;
        assert_eq!(dimensions_label(&stale, &[f], 40.0, 48.0), "40 × Hug");
    }

    // --- caret colour ------------------------------------------------------

    #[test]
    fn red_text_has_a_red_caret() {
        let n = text("Caret", vec![Paint::solid(hex("#FF0000"))]);
        assert_eq!(caret_fill(&n, 2), Some(hex("#FF0000")));
    }

    #[test]
    fn the_caret_follows_the_run_of_the_character_before_it() {
        let mut n = text("ab cd", vec![Paint::solid(hex("#000000"))]);
        if let Some(t) = n.kind.text_mut() {
            let mut style = t.style.clone();
            style.fills = Some(vec![Paint::solid(hex("#FF0000"))]);
            t.runs.push(figcraft_doc::StyleRun {
                start: 3,
                end: 5,
                style,
            });
        }
        assert_eq!(
            caret_fill(&n, 2),
            Some(hex("#000000")),
            "after a black character"
        );
        assert_eq!(
            caret_fill(&n, 4),
            Some(hex("#FF0000")),
            "after a red character"
        );
        assert_eq!(
            caret_fill(&n, 0),
            Some(hex("#000000")),
            "at the start: the first character's"
        );
    }

    #[test]
    fn the_caret_is_opaque_whatever_the_fill_opacity() {
        let mut p = Paint::solid(hex("#336699"));
        p.opacity = 0.2;
        assert_eq!(caret_fill(&text("x", vec![p]), 1).map(|c| c.a), Some(1.0));
    }

    #[test]
    fn gradient_or_missing_fills_have_no_fill_colour() {
        use figcraft_doc::color::{Gradient, GradientKind, PaintKind};
        let mut g = Paint::solid(hex("#FF0000"));
        g.kind = PaintKind::Gradient(Gradient::default_for(GradientKind::Linear, hex("#FF0000")));
        assert_eq!(caret_fill(&text("Caret", vec![g]), 2), None);
        assert_eq!(caret_fill(&text("Caret", vec![]), 2), None);
        let mut hidden = Paint::solid(hex("#FF0000"));
        hidden.visible = false;
        assert_eq!(caret_fill(&text("Caret", vec![hidden]), 2), None);
    }

    #[test]
    fn without_a_solid_fill_the_caret_contrasts_with_the_page() {
        let mut s = Session::new();
        let r = s
            .execute("text.create", &json!({"text": "Caret", "x": 0, "y": 0}))
            .expect("a text can be created");
        let id = id(r);
        assert_eq!(
            caret_fallback(s.doc().expect("a document"), id),
            super::super::hsla(0x000000),
            "the default light page"
        );
        s.execute("page.setBackground", &json!({"color": "#1E1E1E"}))
            .expect("the page background can be set");
        assert_eq!(
            caret_fallback(s.doc().expect("a document"), id),
            super::super::hsla(0xffffff),
            "a dark page"
        );
    }

    #[test]
    fn without_a_solid_fill_the_caret_contrasts_with_the_frame_around_it() {
        let mut s = Session::new();
        let ex = |s: &mut Session, c: &str, p: serde_json::Value| {
            s.execute(c, &p).expect("the command runs")
        };
        let f = ex(
            &mut s,
            "frame.create",
            json!({"x": 0, "y": 0, "width": 300, "height": 200}),
        );
        let f = id(f);
        ex(
            &mut s,
            "node.set",
            json!({"id": f, "props": {"fill": "#222222"}}),
        );
        let r = ex(
            &mut s,
            "text.create",
            json!({"text": "Caret", "x": 20, "y": 20, "parent": f}),
        );
        let id = id(r);
        assert_eq!(
            caret_fallback(s.doc().expect("a document"), id),
            super::super::hsla(0xffffff),
            "inside a dark frame on the light page"
        );
        ex(
            &mut s,
            "node.set",
            json!({"id": f, "props": {"fill": "#F0F0F0"}}),
        );
        assert_eq!(
            caret_fallback(s.doc().expect("a document"), id),
            super::super::hsla(0x000000),
            "inside a light frame"
        );
        // A dark frame drawn at 20% opacity shows the light page through it.
        ex(
            &mut s,
            "node.set",
            json!({"id": f, "props": {"fill": "#222222", "opacity": 0.2}}),
        );
        assert_eq!(
            caret_fallback(s.doc().expect("a document"), id),
            super::super::hsla(0x000000),
            "a faint dark frame on the light page"
        );
        // The same through the colour's own alpha.
        ex(
            &mut s,
            "node.set",
            json!({"id": f, "props": {"fill": "#22222233", "opacity": 1.0}}),
        );
        assert_eq!(
            caret_fallback(s.doc().expect("a document"), id),
            super::super::hsla(0x000000),
            "a dark fill at 20% alpha"
        );
    }
}
