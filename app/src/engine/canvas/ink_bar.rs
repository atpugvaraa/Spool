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

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_engine::board::{
    active_pen, ink_widths, EraserMode, InkPen, ERASER_SIZES, INK_COLORS, INK_WEIGHTS, MAX_PENS,
};
use figcraft_engine::tools::ToolId;
use figcraft_engine::Session;
use gpui::{
    div, point, px, rgb, size, AnyElement, Bounds, Div, Hsla, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Point, Rgba, SharedString, Size, Stateful,
    StatefulInteractiveElement, Styled,
};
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
        active: active_pen(&pens, &session.tool),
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
// The bar's own colours
// ---------------------------------------------------------------------------

// figcraft's dark toolbar, until Spool's theme grows a token for the bar. The ink chips
// themselves are the engine's colours, below.

fn bar_bg() -> Hsla {
    Hsla::from(rgb(0x2b2b2b))
}

fn border() -> Hsla {
    Hsla::from(rgb(0x4a4a4a))
}

fn hover() -> Hsla {
    Hsla::from(rgb(0x3a3a3a))
}

fn chosen() -> Hsla {
    Hsla::from(rgb(0x3d3d3d))
}

fn accent() -> Hsla {
    Hsla::from(rgb(0x4c8dff))
}

fn icon() -> Hsla {
    Hsla::from(rgb(0xd8d8d8))
}

fn white() -> Hsla {
    Hsla::from(rgb(0xffffff))
}

fn black() -> Hsla {
    Hsla::from(rgb(0x000000))
}

/// A figcraft colour (RGBA) as GPUI sees it.
fn ink(c: [u8; 4]) -> Hsla {
    let [r, g, b, a] = c.map(|v| f32::from(v) / 255.0);
    Hsla::from(Rgba { r, g, b, a })
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// The ink bar over the canvas.
pub struct InkBar {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
}

impl InkBar {
    /// The bar reading the one session.
    pub fn new(session: Rc<RefCell<Session>>) -> Self {
        Self { session }
    }

    /// The bar's element: the ink controls while a drawing tool is in effect, the eraser's
    /// while it is, and nothing otherwise.
    pub fn element(self) -> AnyElement {
        let model = {
            let session = self.session.borrow();
            read(&session)
        };
        match model {
            Some(model) if model.draws() => ink_bar(&self.session, &model),
            Some(model) => eraser_bar(&self.session, &model),
            None => div().into_any_element(),
        }
    }
}

/// Run an engine command. There is no other write path.
fn run(session: &Rc<RefCell<Session>>, id: &str, params: Value) {
    let mut session = session.borrow_mut();
    if let Err(error) = session.execute(id, &params) {
        eprintln!("spool_engine_command_failed id={id} error={error}");
    }
}

/// The ink bar: the pens, the colours, the widths and the weight field, wrapped to the room.
fn ink_bar(session: &Rc<RefCell<Session>>, model: &Model) -> AnyElement {
    let tool = model.tool;
    let auto = tool == ToolId::Pencil;
    let chips = INK_COLORS.len() + 1 + usize::from(auto);
    let widths = ink_widths(tool);
    let pens = tool != ToolId::Pencil;
    // Each group on its own: the pens, the colours, then the widths and the weight field.
    let mut groups = Vec::with_capacity(3);
    if pens {
        let cells = model.pens.len() + usize::from(model.pens.len() < MAX_PENS);
        groups.push(group(cells, CELL));
    }
    groups.push(group(chips, SWATCH));
    groups.push(group(widths.len(), CELL) + GAP + DIVIDER + GAP + FIELD_W);
    let (rows, width) = flow(&groups, model.room);
    let height = HEIGHT * rows.last().map_or(1, |row| row + 1) as f32;
    let canvas = Bounds::new(
        point(px(0.0), px(0.0)),
        size(px(model.room + 2.0 * PAD), px(0.0)),
    );
    let at = place(canvas, size(px(width), px(height)), canvas);
    let mut pill = div()
        .id("ink-bar")
        .debug_selector(|| "ink-bar".to_string())
        .absolute()
        .left(px(f32::from(at.x)))
        .bottom(px(BOTTOM))
        .w(px(width))
        .h(px(height))
        .rounded(px(10.0))
        .bg(bar_bg())
        .border_1()
        .border_color(border());
    let rect = Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(height)));
    let mut x_end = 0.0_f32;
    for (k, group_width) in groups.iter().enumerate() {
        let (x, cy) = next_group(rect, &rows, k, x_end);
        if k > 0 && rows.get(k) == rows.get(k - 1) {
            pill = pill.child(divider_at(x_end, cy));
        }
        let content = if pens && k == 0 {
            pens_group(session, model)
        } else if k == usize::from(pens) {
            colors_group(session, model)
        } else {
            widths_group(session, model)
        };
        pill = pill.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(cy - HEIGHT / 2.0))
                .h(px(HEIGHT))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(GAP))
                .child(content),
        );
        x_end = x + group_width;
    }
    pill.into_any_element()
}

/// The eraser bar: the stroke and point erasers and, for the point eraser, its sizes.
fn eraser_bar(session: &Rc<RefCell<Session>>, model: &Model) -> AnyElement {
    let sizes = model.eraser == EraserMode::Point;
    let cells = 2 + if sizes { ERASER_SIZES.len() } else { 0 };
    let width = PAD + cells as f32 * (CELL + GAP) - GAP + if sizes { GAP } else { 0.0 } + PAD;
    let canvas = Bounds::new(
        point(px(0.0), px(0.0)),
        size(px(model.room + 2.0 * PAD), px(0.0)),
    );
    let rect = Bounds::new(point(px(0.0), px(0.0)), size(px(width), px(HEIGHT)));
    let at = place(canvas, size(px(width), px(HEIGHT)), canvas);
    let mut pill = div()
        .id("eraser-bar")
        .debug_selector(|| "eraser-bar".to_string())
        .absolute()
        .left(px(f32::from(at.x)))
        .bottom(px(BOTTOM))
        .w(px(width))
        .h(px(HEIGHT))
        .rounded(px(10.0))
        .bg(bar_bg())
        .border_1()
        .border_color(border());
    for (i, (mode, mark)) in [
        (EraserMode::Stroke, "ink-eraser-stroke"),
        (EraserMode::Point, "ink-eraser-point"),
    ]
    .into_iter()
    .enumerate()
    {
        let dot = if mode == EraserMode::Point {
            div().w(px(10.0)).h(px(10.0)).rounded_full().bg(icon())
        } else {
            div().w(px(12.0)).h(px(12.0)).rounded(px(2.0)).bg(icon())
        };
        let cell = choice(
            action_cell(
                mark.to_string(),
                CELL,
                Rc::clone(session),
                "tool.eraser",
                eraser_mode(mode),
            )
            .child(dot),
            model.eraser == mode,
        );
        pill = pill.child(at_cell(eraser_cell(rect, i), cell));
    }
    if sizes {
        for (i, (name, reach)) in ERASER_SIZES.into_iter().enumerate() {
            let dot = div()
                .w(px(6.0 + 6.0 * i as f32))
                .h(px(6.0 + 6.0 * i as f32))
                .rounded_full()
                .bg(icon());
            let cell = choice(
                action_cell(
                    format!("ink-eraser-size-{name}"),
                    CELL,
                    Rc::clone(session),
                    "tool.eraser",
                    eraser_size(name),
                )
                .child(dot),
                (reach - model.eraser_size).abs() < 1e-9,
            );
            pill = pill.child(at_cell(eraser_cell(rect, 2 + i), cell));
        }
    }
    pill.into_any_element()
}

/// The saved pens (the one in hand ringed), then a cell saving the ink in hand while a slot is
/// free. A right-click on a pen removes it: figcraft's context menu has no host here yet.
fn pens_group(session: &Rc<RefCell<Session>>, model: &Model) -> Div {
    let mut row = div();
    for (i, pen) in model.pens.iter().enumerate() {
        let cell = choice(
            action_cell(
                format!("ink-pen-{i}"),
                CELL,
                Rc::clone(session),
                "tool.pens",
                pen_use(i + 1),
            )
            .child(pen_dot(pen)),
            model.active == Some(i),
        );
        let remove = Rc::clone(session);
        row = row.child(
            cell.on_mouse_down(MouseButton::Right, move |_event, window, _cx| {
                run(&remove, "tool.pens", pen_remove(i + 1));
                window.refresh();
            }),
        );
    }
    if model.pens.len() < MAX_PENS {
        row = row.child(
            action_cell(
                "ink-pen-save".to_string(),
                CELL,
                Rc::clone(session),
                "tool.pens",
                pen_save(None),
            )
            .child(div().text_color(icon()).child("+")),
        );
    }
    row
}

/// The colours: the Pencil's own first, then the palette, then the wheel.
fn colors_group(session: &Rc<RefCell<Session>>, model: &Model) -> Div {
    let mut row = div();
    if model.tool == ToolId::Pencil {
        let cell = choice(
            action_cell(
                "ink-color-auto".to_string(),
                SWATCH,
                Rc::clone(session),
                "tool.ink",
                ink_color(model.tool, "auto"),
            ),
            model.color.is_none(),
        );
        row = row.child(cell.child(auto_swatch()));
    }
    for (name, c) in INK_COLORS.iter() {
        let rgba = c.to_rgba8();
        let cell = choice(
            action_cell(
                format!("ink-color-{name}"),
                SWATCH,
                Rc::clone(session),
                "tool.ink",
                ink_color(model.tool, name),
            ),
            model.color == Some(rgba),
        );
        row = row.child(cell.bg(ink(rgba)).border_color(border()));
    }
    let custom = model
        .color
        .is_some_and(|c| !INK_COLORS.iter().any(|(_, k)| k.to_rgba8() == c));
    row.child(
        div()
            .id("ink-color-custom")
            .debug_selector(|| "ink-color-custom".to_string())
            .w(px(SWATCH))
            .h(px(SWATCH))
            .rounded(px(4.0))
            .border_1()
            .border_color(if custom { accent() } else { border() })
            .child(wheel_dots()),
    )
}

/// The five widths, then a divider and the weight field.
fn widths_group(session: &Rc<RefCell<Session>>, model: &Model) -> Div {
    let mut row = div();
    for (i, w) in ink_widths(model.tool).into_iter().enumerate() {
        let cell = choice(
            action_cell(
                format!("ink-width-{i}"),
                CELL,
                Rc::clone(session),
                "tool.ink",
                ink_weight(model.tool, w),
            )
            .child(
                div()
                    .w(px(DOT_RADII[i] * 2.0))
                    .h(px(DOT_RADII[i] * 2.0))
                    .rounded_full()
                    .bg(icon()),
            ),
            (model.weight - w).abs() < 1e-9,
        );
        row = row.child(cell);
    }
    row.child(div().w(px(DIVIDER)).h(px(16.0)).bg(border()))
        .child(weight_field(session, model))
}

/// The stroke weight, stepped by a point: figcraft's typed field needs a text input the
/// toolbar host does not exist yet to provide.
fn weight_field(session: &Rc<RefCell<Session>>, model: &Model) -> Div {
    let (lo, hi) = (*INK_WEIGHTS.start(), *INK_WEIGHTS.end());
    let step = |delta: f64| ink_weight(model.tool, (model.weight + delta).clamp(lo, hi));
    div()
        .w(px(FIELD_W))
        .h(px(24.0))
        .rounded(px(6.0))
        .bg(bar_bg())
        .border_1()
        .border_color(border())
        .flex()
        .flex_row()
        .items_center()
        .child(
            action_cell(
                "ink-weight-down".to_string(),
                20.0,
                Rc::clone(session),
                "tool.ink",
                step(-1.0),
            )
            .child(div().text_color(icon()).child("-")),
        )
        .child(
            div()
                .debug_selector(|| "ink-weight-value".to_string())
                .w(px(30.0))
                .flex()
                .justify_center()
                .text_color(icon())
                .text_sm()
                .child(format!("{:.1}", model.weight)),
        )
        .child(
            action_cell(
                "ink-weight-up".to_string(),
                20.0,
                Rc::clone(session),
                "tool.ink",
                step(1.0),
            )
            .child(div().text_color(icon()).child("+")),
        )
}

/// A cell that runs one engine command when clicked, with a debug selector for window tests.
fn action_cell(
    key: String,
    size: f32,
    session: Rc<RefCell<Session>>,
    command: &'static str,
    params: Value,
) -> Stateful<Div> {
    let debug = key.clone();
    div()
        .id(SharedString::from(key))
        .debug_selector(move || debug.clone())
        .w(px(size))
        .h(px(size))
        .rounded(px(6.0))
        .border_1()
        .border_color(border())
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|style| style.bg(hover()))
        .on_click(move |_event, window, _cx| {
            run(&session, command, params.clone());
            window.refresh();
        })
}

/// A cell ringed in the accent while it is the choice.
fn choice(mut cell: Stateful<Div>, on: bool) -> Stateful<Div> {
    if on {
        cell = cell.bg(chosen()).border_color(accent());
    }
    cell
}

/// A divider between two groups on one row.
fn divider_at(x: f32, cy: f32) -> AnyElement {
    div()
        .absolute()
        .left(px(x))
        .top(px(cy - 8.0))
        .w(px(DIVIDER))
        .h(px(16.0))
        .bg(border())
        .into_any_element()
}

/// A cell of the eraser bar at `cell`, inside the bar.
fn at_cell(cell: Bounds<Pixels>, child: impl IntoElement) -> AnyElement {
    div()
        .absolute()
        .left(cell.left())
        .top(cell.top())
        .w(cell.size.width)
        .h(cell.size.height)
        .child(child)
        .into_any_element()
}

/// A saved pen in its cell: a dot in its colour as large as its width is among its tool's
/// (a Highlighter's square and see-through, as its ink is).
fn pen_dot(pen: &InkPen) -> Div {
    let widths = ink_widths(pen.tool());
    let i = widths
        .iter()
        .position(|w| *w >= pen.weight)
        .unwrap_or(widths.len() - 1);
    let radius = DOT_RADII[i].max(3.0) + 1.0;
    let mut color = ink(pen.color.to_rgba8());
    if pen.highlighter {
        color.a *= 0.6;
    }
    let dot = div()
        .w(px(radius * 2.0))
        .h(px(radius * 2.0))
        .bg(color)
        .border_1()
        .border_color(border());
    if pen.highlighter {
        dot.rounded(px(2.0))
    } else {
        dot.rounded_full()
    }
}

/// The Pencil's own colour: white over black, as it is black or white by the page.
fn auto_swatch() -> Div {
    div()
        .w(px(SWATCH - 4.0))
        .h(px(SWATCH - 4.0))
        .rounded(px(3.0))
        .bg(white())
        .child(div().w(px((SWATCH - 4.0) / 2.0)).h_full().bg(black()))
}

/// The wheel chip: the ink colours as a ring, since GPUI has no conic gradient.
fn wheel_dots() -> Div {
    let mut wheel = div().relative().w(px(SWATCH)).h(px(SWATCH));
    let radius = SWATCH / 2.0 - 3.0;
    for (i, (_, c)) in INK_COLORS.iter().enumerate() {
        let angle = i as f32 / INK_COLORS.len() as f32 * std::f32::consts::TAU;
        let (x, y) = (
            SWATCH / 2.0 + radius * angle.cos() - 3.0,
            SWATCH / 2.0 + radius * angle.sin() - 3.0,
        );
        wheel = wheel.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .w(px(6.0))
                .h(px(6.0))
                .rounded_full()
                .bg(ink(c.to_rgba8())),
        );
    }
    wheel.child(
        div()
            .absolute()
            .left(px(SWATCH / 2.0 - 2.0))
            .top(px(SWATCH / 2.0 - 2.0))
            .w(px(4.0))
            .h(px(4.0))
            .rounded_full()
            .bg(bar_bg()),
    )
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use figcraft_doc::Document;
    use gpui::{Context, Modifiers, Render, TestAppContext, VisualTestContext, Window};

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
        assert_eq!(
            (x, cy),
            (PAD, HEIGHT / 2.0),
            "the first group starts the row"
        );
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
        assert_eq!(
            f32::from(at.x),
            400.0,
            "centred on the canvas it floats over"
        );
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
        // The UI numbers pens from 0 and the engine's command is 1-based:
        // the call site passes `i + 1`, and the builders keep that spelling.
        assert_eq!(pen_use(1), json!({ "use": 1 }));
        assert_eq!(pen_save(Some(2)), json!({ "save": 2 }), "saved over slot 2");
        assert_eq!(
            pen_save(None),
            json!({ "save": true }),
            "the first free slot"
        );
        assert_eq!(pen_remove(2), json!({ "remove": 2 }));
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
        assert_eq!(model.eraser_size, figcraft_engine::board::ERASER_SIZES[2].1);
    }

    // --- the bar, in a real window -----------------------------------------

    /// The bar on its own, in a window.
    struct BarView {
        session: Rc<RefCell<Session>>,
    }

    impl Render for BarView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
                .w(px(1200.0))
                .h(px(400.0))
                .child(InkBar::new(self.session.clone()).element())
        }
    }

    /// The bar, drawn in a window of its own.
    fn open_bar(cx: &mut TestAppContext, session: Rc<RefCell<Session>>) -> &mut VisualTestContext {
        let (view, window) = crate::engine::ui::test_window(cx, move |_, _| BarView { session });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(400.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        window
    }

    #[gpui::test]
    fn the_ink_bar_is_drawn_and_a_colour_chip_sets_the_ink(cx: &mut TestAppContext) {
        let session = Rc::new(RefCell::new(Session::with_document(Document::new(
            "Project",
        ))));
        session.borrow_mut().tool.tool = ToolId::Marker;
        let window = open_bar(cx, session.clone());
        assert!(
            window.debug_bounds("ink-bar").is_some(),
            "the ink bar is drawn while the marker is the tool"
        );
        let before = session.borrow().tool.board.marker;
        let chip = window.debug_bounds("ink-color-red").expect("the red chip");
        let at = chip.center();
        window.simulate_mouse_down(at, MouseButton::Left, Modifiers::none());
        window.simulate_mouse_up(at, MouseButton::Left, Modifiers::none());
        let after = session.borrow().tool.board.marker;
        assert_ne!(after, before, "the click changed the ink in hand");
        let red = INK_COLORS
            .iter()
            .find(|(name, _)| *name == "red")
            .map(|(_, c)| *c);
        assert_eq!(Some(after), red, "and it is the red the chip stands for");
    }

    #[gpui::test]
    fn the_eraser_bar_offers_its_sizes_only_for_the_point_eraser(cx: &mut TestAppContext) {
        let session = Rc::new(RefCell::new(Session::with_document(Document::new(
            "Project",
        ))));
        {
            let mut session = session.borrow_mut();
            // The eraser is a board tool: a design page has none.
            session
                .execute("file.newBoard", &json!({}))
                .expect("a board opens");
            session.tool.tool = ToolId::Eraser;
            session.tool.board.eraser = EraserMode::Stroke;
        }
        let window = open_bar(cx, session.clone());
        assert!(
            window.debug_bounds("eraser-bar").is_some(),
            "the eraser bar is drawn"
        );
        assert!(
            window.debug_bounds("ink-eraser-size-small").is_none(),
            "the stroke eraser has no sizes"
        );
        let mode = window
            .debug_bounds("ink-eraser-point")
            .expect("the point eraser's cell");
        let at = mode.center();
        window.simulate_click(at, Modifiers::none());
        window.run_until_parked();
        assert_eq!(
            session.borrow().tool.board.eraser,
            EraserMode::Point,
            "the click chose the point eraser"
        );
        assert!(
            window.debug_bounds("ink-eraser-size-small").is_some(),
            "and its sizes are drawn"
        );
    }
}
