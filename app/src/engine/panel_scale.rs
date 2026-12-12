//! The Scale tool's panel, model side.
//!
//! Ported from figcraft's `ui-egui/src/panels/scale_panel.rs`. This slice is
//! the model and the command builders only; the drawing comes in a later
//! commit.
//!
//! # The engine does the work
//!
//! Every edit is an engine command, with the engine's own parameter names:
//!
//! | command | params |
//! |---|---|
//! | `transform.scale` | `ids`, `factor`, `cx`, `cy` (the pivot; default top-left) |
//! | `tool.scaleAnchor` | `anchor` (`tl\|t\|tr\|l\|c\|r\|bl\|b\|br`) |
//! | `tool.set` | `tool: "move"` |
//!
//! `transform.scale` is what makes the tool more than a resize: strokes,
//! effects, corner radii and text scale with the layers. The anchor is the
//! engine's `tool.scaleAnchor`, the point of the selection that stays put.
//!
//! # The model
//!
//! [`ScaleModel`] is the selection's bounds as one [`Fold`] (a rectangle when
//! the selection has bounds, *Not set* when it has none) plus the chosen
//! [`Anchor`]. [`usable_factor`] and [`side_factor`] are the panel's one rule
//! for what a factor may be: a finite number above zero, not about 1, clamped
//! to the engine-friendly 0.01–100. [`commands`] turns a committed factor into
//! the batch Enter runs: scale, remember the anchor, hand the canvas back to
//! Move.

use figcraft_doc::{Document, NodeId};
use figcraft_geom::kurbo;
use serde_json::{json, Value};

use crate::inspector::fold::Fold;

// ═══════════════════════════════════════════════════════════════════════════
// The anchor
// ═══════════════════════════════════════════════════════════════════════════

/// The point of the selection that stays put while scaling: a 3 × 3 grid,
/// named the way the engine spells it (`tl` … `br`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Anchor {
    /// Top left.
    Tl,
    /// Top centre.
    T,
    /// Top right.
    Tr,
    /// Middle left.
    L,
    /// Centre. The default, as `tool.scaleAnchor` defaults to `c`.
    #[default]
    C,
    /// Middle right.
    R,
    /// Bottom left.
    Bl,
    /// Bottom centre.
    B,
    /// Bottom right.
    Br,
}

impl Anchor {
    /// All nine anchors in reading order: left to right, top to bottom.
    pub const ALL: [Self; 9] = [
        Self::Tl,
        Self::T,
        Self::Tr,
        Self::L,
        Self::C,
        Self::R,
        Self::Bl,
        Self::B,
        Self::Br,
    ];

    /// The engine's spelling of this anchor, the one `tool.scaleAnchor` takes.
    pub fn name(self) -> &'static str {
        match self {
            Self::Tl => "tl",
            Self::T => "t",
            Self::Tr => "tr",
            Self::L => "l",
            Self::C => "c",
            Self::R => "r",
            Self::Bl => "bl",
            Self::B => "b",
            Self::Br => "br",
        }
    }

    /// The pivot for scaling `bounds` about this anchor, in page coordinates.
    pub fn point(self, bounds: kurbo::Rect) -> (f64, f64) {
        let (fx, fy) = self.fractions();
        (
            bounds.x0 + bounds.width() * fx,
            bounds.y0 + bounds.height() * fy,
        )
    }

    /// Where the anchor sits inside the bounds: 0 start, 0.5 middle, 1 end.
    fn fractions(self) -> (f64, f64) {
        let fx = match self {
            Self::Tl | Self::T | Self::Tr => 0.0,
            Self::L | Self::C | Self::R => 0.5,
            Self::Bl | Self::B | Self::Br => 1.0,
        };
        let fy = match self {
            Self::Tl | Self::L | Self::Bl => 0.0,
            Self::T | Self::C | Self::B => 0.5,
            Self::Tr | Self::R | Self::Br => 1.0,
        };
        (fx, fy)
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// What the Scale panel shows: the selection's union bounds and the anchor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScaleModel {
    /// The union of the selection's bounds; *Not set* when nothing selected
    /// has bounds.
    pub bounds: Fold<kurbo::Rect>,
    /// The point that stays put. Centre until the user picks another.
    pub anchor: Anchor,
}

impl ScaleModel {
    /// Read the model from the document.
    ///
    /// The anchor is the engine's tool state, which this model does not read:
    /// it stays [`Anchor::C`], the engine's own default, until a later slice
    /// threads the session's `tool.scale_anchor` through.
    pub fn read(doc: &Document, selection: &[NodeId]) -> Self {
        Self {
            bounds: doc.bounds_of(selection).into(),
            anchor: Anchor::default(),
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The factor
// ═══════════════════════════════════════════════════════════════════════════

/// A factor worth running: finite, above zero, not about 1 (nothing would
/// change), clamped to 0.01–100.
///
/// `None` for anything else, so a bad number in a field does nothing rather
/// than emptying the selection.
pub fn usable_factor(factor: f64) -> Option<f64> {
    if !factor.is_finite() || factor <= 0.0 || (factor - 1.0).abs() <= 1e-9 {
        return None;
    }
    Some(factor.clamp(0.01, 100.0))
}

/// The factor that turns `side` into `target`, e.g. a width field: the typed
/// width over the selection's width.
///
/// `None` when `side` is not a usable side (not finite, or zero), so a
/// degenerate bounds cannot divide by zero.
pub fn side_factor(side: f64, target: f64) -> Option<f64> {
    if !side.is_finite() || side == 0.0 {
        return None;
    }
    usable_factor(target / side)
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// One engine command the Scale panel can run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScaleCommand {
    /// `transform.scale`: scale the selection by `factor` about `pivot`.
    Scale { factor: f64, pivot: (f64, f64) },
    /// `tool.scaleAnchor`: remember which point stays put.
    Anchor(Anchor),
    /// `tool.set` back to the Move tool.
    MoveTool,
}

impl ScaleCommand {
    /// The engine's command id.
    pub fn id(self) -> &'static str {
        match self {
            Self::Scale { .. } => "transform.scale",
            Self::Anchor(_) => "tool.scaleAnchor",
            Self::MoveTool => "tool.set",
        }
    }

    /// The command's params object.
    ///
    /// `selection` is the ids `transform.scale` targets; the other commands
    /// ignore it.
    pub fn params(self, selection: &[NodeId]) -> Value {
        match self {
            Self::Scale { factor, pivot } => json!({
                "ids": selection,
                "factor": factor,
                "cx": pivot.0,
                "cy": pivot.1,
            }),
            Self::Anchor(anchor) => json!({ "anchor": anchor.name() }),
            Self::MoveTool => json!({ "tool": "move" }),
        }
    }

    /// The id and params together, as [`commands`] returns them.
    pub fn command(self, selection: &[NodeId]) -> (&'static str, Value) {
        (self.id(), self.params(selection))
    }
}

/// The batch one committed scale runs, in order: scale the selection about
/// the anchor when the factor changes anything, remember the anchor, and hand
/// the canvas back to Move (Enter ends the tool, as in figcraft).
///
/// The factor goes through [`usable_factor`], so a factor of 1 or a bad
/// number emits no scale, only the anchor and the return to Move.
pub fn commands(
    selection: &[NodeId],
    bounds: kurbo::Rect,
    anchor: Anchor,
    factor: f64,
) -> Vec<(&'static str, Value)> {
    let mut commands = Vec::with_capacity(3);
    if let Some(factor) = usable_factor(factor) {
        commands.push(
            ScaleCommand::Scale {
                factor,
                pivot: anchor.point(bounds),
            }
            .command(selection),
        );
    }
    commands.push(ScaleCommand::Anchor(anchor).command(selection));
    commands.push(ScaleCommand::MoveTool.command(selection));
    commands
}
