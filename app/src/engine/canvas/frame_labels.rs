//! Frame labels and stats: a top-level frame's name and its layer count.
//!
//! Ported from figcraft's `ui-egui/src/canvas/frame_labels.rs` and
//! `canvas/frame_stats.rs`, which are the specification.
//!
//! # What a frame label is
//!
//! A frame's name sits just above its top edge, a section's name is a pill
//! inside its top-left corner, and on a rotated frame the label is placed along
//! the top edge as seen: [`label_edge`] returns the corner to start at, the
//! angle the edge reads along, and the edge's length, so the label is cut to
//! the edge. A mirrored frame reads left to right as far as its rotation
//! allows, and the label always sits on the side away from the frame.
//!
//! Each label's area is published to the engine (`Session::tool.labels`), so
//! pressing a label selects and drags its frame like pressing the frame itself.
//!
//! # The GPUI limit
//!
//! GPUI at this revision cannot turn a text run: there is no rotated text in
//! the text system. A rotated frame's label is therefore placed at the turned
//! edge's corner (the placement is the reference's) but drawn axis-aligned, and
//! the area published for hit testing is the axis-aligned area that was drawn,
//! not the reference's turned quad. Hit testing matches what the reader sees.
//!
//! # Frame statistics
//!
//! [`FrameStats`] keeps the reference's model: frames drawn, repaint requests
//! by call site, and the frames timed with their mean and longest build. GPUI
//! has no repaint-cause feed like egui's, so [`FrameStats::record`] takes the
//! call sites as an argument rather than reading them from a context; the
//! `times`/`causes` JSON keeps the reference's wording exactly.
//!
//! # What is not here
//!
//! The reference's rename field (`rename_field`, `commit_released_rename`) is
//! UI state over the label: Spool has no label rename flow yet, so there is
//! nothing to port it onto.

use std::collections::BTreeMap;

use figcraft_doc::{Node, NodeKind};
use gpui::{point, rgb, Hsla, Point as GPoint};
use serde_json::{json, Value};

use super::Palette;
use crate::theme;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// Where a label goes on screen: the corner it starts at, the angle it reads
/// along (radians, clockwise on screen) and the length of the frame's edge
/// along that direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelEdge {
    /// The screen point the label starts at.
    pub corner: GPoint<f32>,
    /// The direction the label reads along, clockwise from the screen's x axis.
    pub angle: f32,
    /// The length of the frame's edge along that direction.
    pub len: f32,
}

/// The label edge of a frame whose local corners `(0, 0)`, `(w, 0)` and
/// `(0, h)` show at `p00`, `p10` and `p01`: its top edge as seen, read along the
/// frame's rotation.
///
/// A mirrored frame reads left to right as far as its rotation allows (a
/// flipped frame's label isn't upside down), and the label always sits on the
/// side away from the frame.
pub fn label_edge(p00: GPoint<f32>, p10: GPoint<f32>, p01: GPoint<f32>) -> LabelEdge {
    let ex = point(p10.x - p00.x, p10.y - p00.y);
    let ey = point(p01.x - p00.x, p01.y - p00.y);
    let len = (ex.x * ex.x + ex.y * ex.y).sqrt();
    if !len.is_finite() || len <= 1e-3 {
        return LabelEdge {
            corner: p00,
            angle: 0.0,
            len: 0.0,
        };
    }
    let mirrored = ex.x * ey.y - ex.y * ey.x < 0.0;
    // Read along local -x (starting at x = w) when that is the upright way for
    // a mirrored frame.
    let reversed = mirrored && ex.x < 0.0;
    let d = if reversed { point(-ex.x, -ex.y) } else { ex };
    // "Up" for the text; the label goes on the edge whose outside that is.
    let up = point(d.y, -d.x);
    let bottom = up.x * ey.x + up.y * ey.y > 0.0;
    let corner = point(
        p00.x + if reversed { ex.x } else { 0.0 } + if bottom { ey.x } else { 0.0 },
        p00.y + if reversed { ex.y } else { 0.0 } + if bottom { ey.y } else { 0.0 },
    );
    LabelEdge {
        corner,
        angle: d.y.atan2(d.x),
        len,
    }
}

/// The text of a node's label: its name, or its kind's name when it has none.
pub fn label_text(n: &Node) -> &str {
    if n.name.is_empty() {
        n.kind.label()
    } else {
        &n.name
    }
}

/// `text` cut to `max_width` with an ellipsis, keeping its start, `width`
/// measuring a candidate.
///
/// Keeping the logical start is what a right-to-left name wants too: its start
/// is on the right, so the ellipsis lands at the visual end (the left) once the
/// text is shaped.
pub fn elide(text: &str, max_width: f32, mut width: impl FnMut(&str) -> f32) -> String {
    if width(text) <= max_width {
        return text.to_owned();
    }
    const ELLIPSIS: &str = "…";
    let mut end = text.len();
    while let Some((i, _)) = text[..end].char_indices().next_back() {
        end = i;
        let candidate = format!("{}{ELLIPSIS}", &text[..end]);
        if width(&candidate) <= max_width {
            return candidate;
        }
    }
    ELLIPSIS.to_owned()
}

/// Why a label is drawn in its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emphasis {
    /// An ordinary frame.
    Normal,
    /// The pointer is over it.
    Hovered,
    /// It is selected.
    Selected,
    /// It is a component or a component set, drawn in the component colour.
    Component,
}

impl Emphasis {
    /// The emphasis of `n`, given whether it is selected or hovered.
    pub fn of(n: &Node, selected: bool, hovered: bool) -> Self {
        if matches!(
            n.kind,
            NodeKind::Component { .. } | NodeKind::ComponentSet { .. }
        ) {
            Self::Component
        } else if selected {
            Self::Selected
        } else if hovered {
            Self::Hovered
        } else {
            Self::Normal
        }
    }

    /// The label's colour: a component's own colour, the accent when selected
    /// or hovered, else secondary text.
    pub fn colour(self, pal: &Palette) -> Hsla {
        match self {
            Self::Component => pal.component,
            Self::Selected | Self::Hovered => pal.accent,
            Self::Normal => pal.ink_soft,
        }
    }

    /// A section title's pill fill.
    pub fn fill(self, pal: &Palette) -> Hsla {
        match self {
            Self::Selected => pal.accent,
            _ => Hsla::from(rgb(theme::SURFACE_HOVER)),
        }
    }

    /// A section title's ink.
    pub fn ink(self, pal: &Palette) -> Hsla {
        if self == Self::Selected {
            pal.white
        } else {
            pal.ink
        }
    }
}

// ---------------------------------------------------------------------------
// Frame statistics
// ---------------------------------------------------------------------------

/// How many of the most frequent repaint causes [`FrameStats::causes`] lists.
const TOP_CAUSES: usize = 12;

/// Frame statistics for spotting wasted redraws: how many frames were drawn,
/// what asked for them (the `file:line` of each repaint request) and how long
/// building them took, read as [`FrameStats::times`] and [`FrameStats::causes`]
/// and reset with [`FrameStats::reset`]. An idle window should draw no frames
/// at all.
#[derive(Default, Debug, PartialEq)]
pub struct FrameStats {
    /// Frames drawn since the app started (or the last reset).
    pub frames: u64,
    /// Repaint requests by call site, counted once per frame they asked for.
    causes: BTreeMap<(&'static str, u32), u64>,
    /// The frames timed ([`Self::timed`]), their milliseconds together and the
    /// longest.
    timed: u64,
    total_ms: f64,
    max_ms: f64,
}

impl FrameStats {
    /// Count this frame and what asked for it (call once a frame).
    ///
    /// GPUI has no repaint-cause feed, so the caller passes the call sites it
    /// knows asked for this frame; an empty slice is a frame with no known
    /// cause.
    pub fn record(&mut self, causes: &[(&'static str, u32)]) {
        self.frames += 1;
        for c in causes {
            *self.causes.entry(*c).or_default() += 1;
        }
    }

    /// A frame took `ms` to build (the UI pass, before it is painted).
    pub fn timed(&mut self, ms: f64) {
        self.timed += 1;
        self.total_ms += ms;
        self.max_ms = self.max_ms.max(ms);
    }

    /// The frames timed since the last reset: `{frames, meanMs, maxMs}`.
    pub fn times(&self) -> Value {
        let mean = if self.timed == 0 {
            0.0
        } else {
            self.total_ms / self.timed as f64
        };
        json!({"frames": self.timed, "meanMs": mean, "maxMs": self.max_ms})
    }

    /// Forget everything counted so far.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// The most frequent repaint causes, most frequent first:
    /// `[{at: "file:line", count}]`.
    pub fn causes(&self) -> Value {
        let mut top: Vec<(&(&'static str, u32), &u64)> = self.causes.iter().collect();
        top.sort_by(|a, b| b.1.cmp(a.1));
        top.into_iter()
            .take(TOP_CAUSES)
            .map(|((file, line), n)| json!({"at": format!("{file}:{line}"), "count": n}))
            .collect()
    }
}
