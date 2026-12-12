//! The ink bar: while the Pencil, Marker or Highlighter is the tool, its colour and stroke
//! weight float above the canvas, so they are chosen before drawing (#2395; `tool.ink`). Each
//! tool keeps its own for the session. Five widths sit beside the weight field, and the Marker's
//! and Highlighter's bar starts with up to three saved pens (#2641; `tool.pens`), kept with the
//! preferences. While the Eraser is the tool, the bar offers its two modes and the point
//! eraser's sizes instead (#2641; `tool.eraser`).
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/ink_bar.rs`, which is the specification.
//!
//! # The commands
//!
//! Every write goes through the engine, like everything else in Spool:
//!
//! | command | params |
//! |---|---|
//! | `tool.ink` | `tool`, and `color` (a name, `auto`, or a hex) or `weight` |
//! | `tool.pens` | `use`, `save` or `remove`, a pen's 1-based slot (or `save: true`) |
//! | `tool.eraser` | `mode`, and `size` for the point eraser |
//!
//! # Not ported
//!
//! - figcraft's typed stroke-weight field: typed entry needs an entity-owned focus and text
//!   input, which the toolbar host does not exist yet to provide. The field here shows the
//!   weight and steps it with − and +, clamped to what the engine takes.
//! - The colour picker behind the wheel chip: the wheel is drawn, and a colour it has no
//!   picker for yet is only shown as chosen.
//! - A pen's context menu: a right-click on a saved pen removes it instead, since there is no
//!   popup host here yet.

use figcraft_engine::Session;
use figcraft_engine::board::{EraserMode, InkPen, INK_WEIGHTS};
use figcraft_engine::tools::ToolId;
use gpui::{point, px, size, Bounds, Pixels, Point, Size};
use serde_json::{json, Value};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The bar's height: one row of controls.
pub const HEIGHT: f32 = 40.0;

/// The bar's bottom edge, above the canvas's. It floats over the toolbar pill's place; until
/// the pill is a surface of its own this is the whole gap.
pub const BOTTOM: f32 = 64.0;

/// A cell of the eraser bar, and of the ink bar's widths and pens.
const CELL: f32 = 28.0;

/// A colour chip's side.
const SWATCH: f32 = 20.0;

/// The room between two cells.
const GAP: f32 = 6.0;

/// The padding at each end of a row, and between two groups on one row.
const PAD: f32 = 8.0;

/// A divider's width.
const DIVIDER: f32 = 1.0;

/// The stroke weight field's width.
const FIELD_W: f32 = 72.0;

/// The radius of each width's dot, finest first.
const DOT_RADII: [f32; 5] = [1.5, 2.5, 4.0, 5.5, 7.5];

// ---------------------------------------------------------------------------
// The layout, as arithmetic
// ---------------------------------------------------------------------------

/// How wide `n` cells `w` wide are, with the gaps between them.
pub fn group(n: usize, w: f32) -> f32 {
    n as f32 * (w + GAP) - GAP
}

/// Rows for groups `groups` wide, each row padded [`PAD`] at its ends and [`PAD`] between its
/// groups: a group goes on the next row when it would make its row wider than `room`. Each
/// group's row, and the widest row's width.
pub fn flow(groups: &[f32], room: f32) -> (Vec<usize>, f32) {
    let mut rows = Vec::with_capacity(groups.len());
    // `end`: where the row's last group ends, from the bar's left edge.
    let (mut row, mut end, mut widest) = (0, 0.0_f32, 0.0_f32);
    for (i, g) in groups.iter().enumerate() {
        let start = if i == 0 { PAD } else { end + PAD };
        if i > 0 && start + g + PAD > room {
            row += 1;
            end = PAD + g;
        } else {
            end = start + g;
        }
        rows.push(row);
        widest = widest.max(end + PAD);
    }
    (rows, widest)
}

/// Where group `k` starts, the group before it ending at `x` (its last cell): after a divider
/// on the same row, or at the start of its own row. With the row's middle.
pub fn next_group(rect: Bounds<Pixels>, rows: &[usize], k: usize, x: f32) -> (f32, f32) {
    let row = rows.get(k).copied().unwrap_or(0);
    let cy = f32::from(rect.top()) + HEIGHT * (row as f32 + 0.5);
    if k > 0 && rows.get(k - 1) == Some(&row) {
        (x + DIVIDER + GAP, cy)
    } else {
        (f32::from(rect.left()) + PAD, cy)
    }
}

/// Where a `bar`-sized bar goes over `pill`, kept [`PAD`] inside `canvas`: centred on the pill,
/// and above it.
pub fn place(pill: Bounds<Pixels>, bar: Size<Pixels>, canvas: Bounds<Pixels>) -> Point<Pixels> {
    let x = f32::from(pill.center().x) - f32::from(bar.width) / 2.0;
    let lo = f32::from(canvas.left()) + PAD;
    let hi = (f32::from(canvas.right()) - PAD - f32::from(bar.width)).max(lo);
    let y = f32::from(pill.top()) - 8.0 - f32::from(bar.height);
    point(px(x.clamp(lo, hi)), px(y))
}

/// Cell `i` of the eraser bar whose box is `bar`: the two modes, then past a divider the sizes.
pub fn eraser_cell(bar: Bounds<Pixels>, i: usize) -> Bounds<Pixels> {
    let after = if i >= 2 { GAP } else { 0.0 };
    let at = point(
        px(f32::from(bar.left()) + PAD + after + i as f32 * (CELL + GAP)),
        px(f32::from(bar.center().y) - CELL / 2.0),
    );
    Bounds::new(at, size(px(CELL), px(CELL)))
}

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// What the bar reads from the session in one go.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// The tool in effect.
    pub tool: ToolId,
    /// The ink in hand, as RGBA: its colour (`None`: the Pencil's own) and its weight.
    pub color: Option<[u8; 4]>,
    pub weight: f64,
    /// The saved pens, for the Marker and Highlighter (none for the Pencil).
    pub pens: Vec<InkPen>,
    /// The saved pen matching the ink in hand, if any.
    pub active: Option<usize>,
    /// What the Eraser takes, and how far the point eraser reaches.
    pub eraser: EraserMode,
    pub eraser_size: f64,
    /// The room the bar has: the canvas's width less its margins.
    pub room: f32,
}

impl Model {
    /// Whether the tool draws ink, rather than erasing.
    pub fn draws(&self) -> bool {
        self.tool != ToolId::Eraser
    }
}

/// The session's state, read once. `None` while the tool is neither a drawing tool nor the
/// Eraser.
pub fn read(session: &Session) -> Option<Model> {
    let tool = session.tool.tool;
    // The viewport's width, in screen pixels: the bar wraps to it.
    let room = session
        .ds()
        .map(|ds| (ds.view.vw as f32 - 2.0 * PAD).max(0.0))
        .unwrap_or(1200.0 - 2.0 * PAD);
    let eraser = session.tool.board.eraser;
    let eraser_size = session.tool.board.eraser_size;
    if tool == ToolId::Eraser {
        return Some(Model {
            tool,
            color: None,
            weight: 0.0,
            pens: Vec::new(),
            active: None,
            eraser,
            eraser_size,
            room,
        });
    }
    let ink = session.tool.ink(tool)?;
    let pens = if tool == ToolId::Pencil {
        Vec::new()
    } else {
        session.prefs.ink_pens.clone()
    };
    Some(Model {
        tool,
        color: ink.color.map(|c| c.to_rgba8()),
        weight: ink.weight,
        active: figcraft_engine::board::active_pen(&pens, &session.tool),
        pens,
        eraser,
        eraser_size,
        room,
    })
}

// ---------------------------------------------------------------------------
// The commands
// ---------------------------------------------------------------------------

/// `tool.ink` with a colour: a name from the ink palette, `auto` (the Pencil's own), or a hex.
pub fn ink_color(tool: ToolId, color: &str) -> Value {
    json!({ "tool": tool.id(), "color": color })
}

/// `tool.ink` with a weight, clamped to what the engine takes.
pub fn ink_weight(tool: ToolId, weight: f64) -> Value {
    let (lo, hi) = (*INK_WEIGHTS.start(), *INK_WEIGHTS.end());
    json!({ "tool": tool.id(), "weight": weight.clamp(lo, hi) })
}

/// `tool.pens` drawing with pen `slot` (1-based).
pub fn pen_use(slot: usize) -> Value {
    json!({ "use": slot })
}

/// `tool.pens` saving the ink in hand: over `slot` (1-based), or the first free one.
pub fn pen_save(slot: Option<usize>) -> Value {
    match slot {
        Some(slot) => json!({ "save": slot }),
        None => json!({ "save": true }),
    }
}

/// `tool.pens` removing pen `slot` (1-based).
pub fn pen_remove(slot: usize) -> Value {
    json!({ "remove": slot })
}

/// `tool.eraser` choosing a mode.
pub fn eraser_mode(mode: EraserMode) -> Value {
    json!({ "mode": mode.id() })
}

/// `tool.eraser` choosing the point eraser's size, by name.
pub fn eraser_size(name: &str) -> Value {
    json!({ "size": name })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use figcraft_doc::Document;

    use super::*;

    #[test]
    fn a_group_is_its_cells_and_the_gaps_between_them() {
        assert_eq!(group(1, 20.0), 20.0);
        assert_eq!(group(3, 20.0), 3.0 * 20.0 + 2.0 * GAP);
    }

    #[test]
    fn groups_flow_onto_a_new_row_when_they_do_not_fit() {
        let (rows, width) = flow(&[100.0, 100.0, 100.0], 300.0);
        assert_eq!(rows, vec![0, 0, 1], "the third group starts a second row");
        assert_eq!(
            width,
            PAD + 100.0 + PAD + 100.0 + PAD,
            "the widest row, both groups and the padding"
        );
    }

    #[test]
    fn the_next_group_keeps_a_divider_between_two_groups_on_one_row() {
        let rect = Bounds::new(point(px(0.0), px(0.0)), size(px(300.0), px(HEIGHT)));
        let rows = [0_usize, 0, 1];
        let (x, cy) = next_group(rect, &rows, 0, 0.0);
        assert_eq!((x, cy), (PAD, HEIGHT / 2.0), "the first group starts the row");
        let (x, cy) = next_group(rect, &rows, 1, 108.0);
        assert_eq!(x, 108.0 + DIVIDER + GAP, "after a divider on the same row");
        assert_eq!(cy, HEIGHT / 2.0);
        let (x, cy) = next_group(rect, &rows, 2, 224.0);
        assert_eq!(x, PAD, "a new row starts at the bar's edge again");
        assert_eq!(cy, HEIGHT * 1.5, "one row lower");
    }

    #[test]
    fn the_bar_is_centred_on_the_pill_and_kept_inside_the_canvas() {
        let canvas = Bounds::new(point(px(0.0), px(0.0)), size(px(1000.0), px(600.0)));
        let bar = size(px(200.0), px(40.0));
        let at = place(canvas, bar, canvas);
        assert_eq!(f32::from(at.x), 400.0, "centred on the canvas it floats over");
        // A canvas narrower than the bar keeps it at the left padding, not off screen.
        let narrow = Bounds::new(point(px(0.0), px(0.0)), size(px(150.0), px(600.0)));
        assert_eq!(f32::from(place(narrow, bar, narrow).x), PAD);
    }

    #[test]
    fn the_eraser_sizes_start_past_a_divider() {
        let bar = Bounds::new(point(px(0.0), px(0.0)), size(px(200.0), px(HEIGHT)));
        let first = eraser_cell(bar, 0);
        assert_eq!(f32::from(first.left()), PAD);
        assert_eq!(f32::from(first.top()), (HEIGHT - CELL) / 2.0);
        let size = eraser_cell(bar, 2);
        assert_eq!(
            f32::from(size.left()),
            PAD + GAP + 2.0 * (CELL + GAP),
            "the sizes are a group of their own"
        );
    }

    #[test]
    fn a_pen_slot_is_one_based_in_a_command() {
        assert_eq!(pen_use(0), json!({ "use": 1 }));
        assert_eq!(pen_save(Some(1)), json!({ "save": 2 }), "saved over slot 2");
        assert_eq!(pen_save(None), json!({ "save": true }), "the first free slot");
        assert_eq!(pen_remove(2), json!({ "remove": 3 }));
    }

    #[test]
    fn an_ink_command_names_the_tool_and_clamps_the_weight() {
        let ink = ink_color(ToolId::Marker, "red");
        assert_eq!(ink["tool"], json!(ToolId::Marker.id()));
        assert_eq!(ink["color"], json!("red"));
        let heavy = ink_weight(ToolId::Pencil, 1000.0);
        assert_eq!(heavy["weight"], json!(*INK_WEIGHTS.end()));
        let light = ink_weight(ToolId::Pencil, 0.0);
        assert_eq!(light["weight"], json!(*INK_WEIGHTS.start()));
    }

    #[test]
    fn an_eraser_command_names_its_mode_and_size() {
        assert_eq!(eraser_mode(EraserMode::Point), json!({ "mode": "point" }));
        assert_eq!(eraser_size("large"), json!({ "size": "large" }));
    }

    #[test]
    fn the_model_reads_the_marker_s_ink_and_its_room() {
        let mut session = Session::with_document(Document::new("Project"));
        session.tool.tool = ToolId::Marker;
        let model = read(&session).expect("the marker draws ink");
        assert_eq!(model.tool, ToolId::Marker);
        assert_eq!(
            model.color,
            Some(session.tool.board.marker.to_rgba8()),
            "the ink in hand is the marker's colour"
        );
        assert!(model.room > 0.0, "the bar knows how much room it has");
    }

    #[test]
    fn the_model_reads_the_eraser_s_mode_and_size() {
        let mut session = Session::with_document(Document::new("Project"));
        session.tool.tool = ToolId::Eraser;
        session.tool.board.eraser = EraserMode::Point;
        session.tool.board.eraser_size = figcraft_engine::board::ERASER_SIZES[2].1;
        let model = read(&session).expect("the eraser has a bar");
        assert!(!model.draws(), "the eraser does not draw ink");
        assert_eq!(model.eraser, EraserMode::Point);
        assert_eq!(
            model.eraser_size,
            figcraft_engine::board::ERASER_SIZES[2].1
        );
    }
}
