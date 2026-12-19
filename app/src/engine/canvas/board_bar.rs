//! Board bar: the toolbar of a board page.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/board_bar.rs`, which is
//! the specification: the small bar floating over a board's selection
//! (colour, shape, text size, connector style; boards hide the Design panel
//! until asked for).
//!
//! # The model
//!
//! [`has`] reads what the selection has that the bar can change: a colour, a
//! shape, text, a sticky size, a connector's line, a table, a code block's
//! language, a link, an image to crop, a mind map's sides, a tape pattern, a
//! stack layout. [`Has::width`] is the bar's width for those parts, and
//! [`place`] puts it over the selection, centred above it or below it when
//! there is no room above.
//!
//! # One layout for painting and hit-testing
//!
//! [`entries`] turns the model into a row of [`Entry`] values; [`layout`]
//! gives each one its rectangle. The painter and the pointer both walk those
//! rectangles, so a control cannot be drawn where it cannot be clicked.
//! [`Entry`]s that need a choice open a [`Menu`], whose rows
//! ([`menu_layout`]) are hit-tested the same way.
//!
//! # The commands
//!
//! Every write goes through the engine, like everything else in Spool:
//!
//! | entry | command |
//! |---|---|
//! | colour | `board.setColor` (the active table cell's id when there is one) |
//! | text size, shape, routing, start/end point | `board.setStyle` |
//! | language | `board.setLanguage` |
//! | mind map layout | `board.mindMapLayout` |
//! | tape pattern | `board.setTapePattern` |
//! | stack layout | `board.stackLayout`, `board.spreadStack` |
//! | open link | `board.openLink` |
//! | crop image | `image.crop` |
//! | table | `board.tableEdit` |
//! | dashes, stroke weight | `node.set` |
//!
//! # What is not here
//!
//! - `choices()`: figcraft's board tool flyouts are built from a toolbar
//!   `Options` enum that Spool does not have, so the flyouts' choices are not
//!   ported; the bar's own menus are.
//! - The colour wheel for connectors, the tape picture picker and the mind map
//!   image items need pickers Spool does not have yet: their menu rows are
//!   shown but do nothing.
//! - `grid_settings` belongs to the Preferences dialog, not the canvas.
//! - The clearance figcraft leaves for the `+` handles and an org chart's
//!   below handle (`board_connect`/`mind_handles`) is not added: Spool has no
//!   such handles yet, so there is nothing to clear.
//! - Shape menus are a single column of names; figcraft draws a grid of
//!   outlines.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::{
    BoardItem, BoardShape, CodeLanguage, Connector, Document, NodeId, Routing, StackLayout,
    StrokeCap, TapePattern, BOARD_COLORS,
};
use figcraft_engine::board::{MindSides, STICKY_SIZES, TEXT_SIZES};
use figcraft_engine::{Session, ViewState};
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, Edges, Hsla, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, PaintQuad, ParentElement, PathBuilder, Pixels,
    Point as GPoint, SharedString, Size, Styled, TextAlign, TextRun, Window,
};
use serde_json::{json, Value};

use super::{page_to_screen, px_point, Viewport};
use crate::theme;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The bar's height, in logical pixels.
pub const BAR_H: f32 = 40.0;
/// The bar's corner radius.
pub const BAR_RADIUS: f32 = 10.0;
/// A control cell's height.
pub const CELL: f32 = 28.0;
/// A colour swatch's size.
pub const SWATCH: f32 = 20.0;
/// The gap between two swatches.
pub const GAP: f32 = 4.0;
/// The room each part takes after its controls (the gap around it).
pub const PART_END: f32 = 8.0;
/// The width of the colours part, without the wheel.
pub const COLOR_PART_W: f32 = BOARD_COLORS.len() as f32 * (SWATCH + GAP) + PART_END;
/// The sticky size menu's width.
const STICKY_W: f32 = 96.0;
/// The language menu's width.
const LANGUAGE_W: f32 = 104.0;
/// The Open link and Crop image buttons' width.
pub const OPEN_W: f32 = 88.0;
/// The mind map layout menu's width.
const MIND_W: f32 = 92.0;
/// The tape pattern menu's width.
const TAPE_W: f32 = 104.0;
/// The stack menu's width.
const STACK_W: f32 = 84.0;
/// A start or end point menu's width.
const CAP_W: f32 = 62.0;
/// The line style menu's width.
const STYLE_W: f32 = CELL + 12.0;
/// The weights the line style menu offers.
pub const WEIGHTS: [f64; 4] = [1.0, 2.0, 4.0, 6.0];
/// A dashed connector's dashes and gaps.
pub const DASHES: [f64; 2] = [8.0, 6.0];
/// A menu row's height.
pub const MENU_ROW: f32 = 26.0;
/// A menu's width.
pub const MENU_W: f32 = 180.0;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// What the selection has that the bar can change.
#[derive(Default)]
pub struct Has {
    color: bool,
    shape: Option<BoardShape>,
    text: bool,
    /// The first selected sticky's text size: stickies take a size menu (not
    /// the S/M/L/XL cells) when they are the only text-bearing objects
    /// selected.
    sticky: Option<f64>,
    connector: Option<Line>,
    table: bool,
    /// The first selected code block's language: the bar ends in the language
    /// menu.
    code: Option<CodeLanguage>,
    /// One link card selected: the bar offers to open its page.
    link: Option<NodeId>,
    /// One layer with an image fill selected: the bar offers to crop it.
    crop: Option<NodeId>,
    /// The sides the first selected mind map node's map grows on.
    mind: Option<MindSides>,
    /// The first selected strip of tape's pattern, and the selected strips.
    tape: Option<(TapePattern, Vec<NodeId>)>,
    /// One sticky stack selected, and how it lies.
    stack: Option<StackLayout>,
}

/// The selected connectors' line as the bar shows it (the first one's), and
/// their ids.
struct Line {
    start: StrokeCap,
    end: StrokeCap,
    weight: f64,
    dashed: bool,
    /// Every selected connector is a mind map's branch: no line types.
    branch: bool,
    /// The first connector's start lies to the right of its end on the canvas,
    /// so the bar shows its end point's menu first.
    start_right: bool,
    ids: Vec<NodeId>,
}

/// What the selected board objects take from the bar (layers that aren't
/// board objects are left out); `None` when none takes anything.
pub fn has(doc: &Document, selection: &[NodeId]) -> Option<Has> {
    let mut h = Has::default();
    for n in selection.iter().filter_map(|id| doc.node(*id)) {
        match &n.board {
            Some(BoardItem::Sticky { .. }) => {
                h.color = true;
                let size = figcraft_engine::board::text_of(doc, n.id)
                    .and_then(|t| doc.node(t))
                    .and_then(|t| t.kind.text())
                    .map_or(figcraft_engine::board::STICKY_TEXT_SIZE, |t| {
                        t.style.font_size
                    });
                h.sticky.get_or_insert(size);
            }
            Some(BoardItem::Ink) => h.color = true,
            Some(BoardItem::Shape { shape, .. }) => {
                h.color = true;
                h.text = true;
                h.shape = Some(*shape);
            }
            Some(BoardItem::Connector(c)) => {
                h.color = true;
                let s = &n.stroke;
                let line = h.connector.get_or_insert_with(|| Line {
                    start: s.cap_start,
                    end: s.cap_end,
                    weight: s.weight,
                    dashed: !s.dashes.is_empty(),
                    branch: true,
                    start_right: start_right(doc, c),
                    ids: Vec::new(),
                });
                line.branch &= c.branch;
                line.ids.push(n.id);
            }
            Some(BoardItem::MindNode { .. }) => {
                // A node's text takes the board colours as its colour.
                h.color = true;
                h.text = true;
                h.mind = h
                    .mind
                    .or_else(|| figcraft_engine::board::mind_sides(doc, n.id));
            }
            Some(BoardItem::Label { .. }) => h.text = true,
            Some(BoardItem::Table) => {
                h.table = true;
                h.color = true;
            }
            Some(BoardItem::CodeBlock { language }) => {
                h.code.get_or_insert(*language);
            }
            Some(BoardItem::Link { .. }) if selection.len() == 1 => h.link = Some(n.id),
            Some(BoardItem::Tape { pattern, .. }) => {
                h.color = true;
                h.tape
                    .get_or_insert_with(|| (*pattern, Vec::new()))
                    .1
                    .push(n.id);
            }
            Some(BoardItem::Stack { layout }) => {
                // A stack's colour is its stickies'.
                h.color = true;
                if selection.len() == 1 {
                    h.stack = Some(*layout);
                }
            }
            None if selection.len() == 1
                && n.kind.is_shape()
                && figcraft_engine::cmd::image::top_image_fill(n).is_some() =>
            {
                h.crop = Some(n.id);
            }
            Some(
                BoardItem::Stamp { .. }
                | BoardItem::Sticker { .. }
                | BoardItem::Link { .. }
                | BoardItem::StackCount,
            )
            | None => {}
        }
    }
    (h.color
        || h.text
        || h.connector.is_some()
        || h.table
        || h.code.is_some()
        || h.link.is_some()
        || h.crop.is_some()
        || h.mind.is_some()
        || h.tape.is_some()
        || h.stack.is_some())
    .then_some(h)
}

/// Whether connector `c`'s start lies to the right of its end on the canvas.
fn start_right(doc: &Document, c: &Connector) -> bool {
    let points = figcraft_engine::board::route(doc, c).unwrap_or_default();
    matches!((points.first(), points.last()), (Some(a), Some(b)) if a.x > b.x)
}

impl Has {
    /// The bar's width for these parts.
    pub fn width(&self) -> f32 {
        let entries = entries(self);
        8.0 + slots(&entries).into_iter().sum::<f32>()
    }
}

// ---------------------------------------------------------------------------
// Entries
// ---------------------------------------------------------------------------

/// Which end of a connector a menu is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Start,
    End,
}

/// One control of the bar, before it is placed.
#[derive(Clone, Debug, PartialEq)]
pub enum Entry {
    /// A board colour, by name.
    Color(&'static str),
    /// The shape menu.
    Shape(BoardShape),
    /// A text size cell: its label and the size it sets.
    TextSize(&'static str, f64),
    /// The sticky text size menu.
    StickySize(f64),
    /// The table button.
    Table,
    /// The code language menu.
    Language(CodeLanguage),
    /// The mind map layout menu.
    Mind(MindSides),
    /// The tape pattern menu, and the selected strips it sets.
    Tape(TapePattern, Vec<NodeId>),
    /// The stack layout menu.
    Stack(StackLayout),
    /// A connector routing cell.
    Routing(Routing),
    /// A start or end point menu.
    Cap(End, StrokeCap),
    /// The line style menu, as the first selected connector shows it.
    LineStyle { weight: f64, dashed: bool },
    /// The Open link button.
    OpenLink(NodeId),
    /// The Crop image button.
    Crop(NodeId),
}

impl Entry {
    /// The control's width, without the room after it.
    pub fn width(&self) -> f32 {
        match self {
            Entry::Color(_) => SWATCH + GAP,
            Entry::Shape(_) => CELL + 12.0 + GAP,
            Entry::TextSize(..) => CELL + 2.0,
            Entry::StickySize(_) => STICKY_W,
            Entry::Table => OPEN_W,
            Entry::Language(_) => LANGUAGE_W,
            Entry::Mind(_) => MIND_W,
            Entry::Tape(..) => TAPE_W,
            Entry::Stack(_) => STACK_W,
            Entry::Routing(_) => CELL + 2.0,
            Entry::Cap(..) => CAP_W + 2.0,
            Entry::LineStyle { .. } => STYLE_W,
            Entry::OpenLink(_) | Entry::Crop(_) => OPEN_W,
        }
    }
}

/// The row of controls the bar shows for `has`.
pub fn entries(has: &Has) -> Vec<Entry> {
    let mut out = Vec::new();
    if has.color {
        for (name, _) in BOARD_COLORS {
            out.push(Entry::Color(name));
        }
        // The colour wheel for connectors is a picker Spool does not have yet.
    }
    if let Some(shape) = has.shape {
        out.push(Entry::Shape(shape));
    }
    if has.text {
        for (label, value) in TEXT_SIZES {
            out.push(Entry::TextSize(label, value));
        }
    } else if let Some(size) = has.sticky {
        out.push(Entry::StickySize(size));
    }
    if has.table {
        out.push(Entry::Table);
    }
    if let Some(language) = has.code {
        out.push(Entry::Language(language));
    }
    if let Some(sides) = has.mind {
        out.push(Entry::Mind(sides));
    }
    if let Some((pattern, ids)) = &has.tape {
        out.push(Entry::Tape(*pattern, ids.clone()));
    }
    if let Some(layout) = has.stack {
        out.push(Entry::Stack(layout));
    }
    if let Some(line) = &has.connector {
        if !line.branch {
            for routing in [Routing::Straight, Routing::Elbow, Routing::Curved] {
                out.push(Entry::Routing(routing));
            }
        }
        // Each end's menu sits on the side where that end lies on the canvas.
        let ends = if line.start_right {
            [(End::End, line.end), (End::Start, line.start)]
        } else {
            [(End::Start, line.start), (End::End, line.end)]
        };
        for (end, cap) in ends {
            out.push(Entry::Cap(end, cap));
        }
        out.push(Entry::LineStyle {
            weight: line.weight,
            dashed: line.dashed,
        });
    }
    if let Some(id) = has.link {
        out.push(Entry::OpenLink(id));
    }
    if let Some(id) = has.crop {
        out.push(Entry::Crop(id));
    }
    out
}

/// The room after each entry: a group's end, or a menu's edge.
fn pad_after(entry: &Entry, next: Option<&Entry>) -> f32 {
    match entry {
        Entry::Color(_) if !matches!(next, Some(Entry::Color(_))) => PART_END,
        Entry::Routing(_) if !matches!(next, Some(Entry::Routing(_))) => PART_END,
        Entry::Cap(..) if !matches!(next, Some(Entry::Cap(..))) => PART_END,
        Entry::Shape(_)
        | Entry::StickySize(_)
        | Entry::Language(_)
        | Entry::Mind(_)
        | Entry::Tape(..)
        | Entry::Stack(_)
        | Entry::LineStyle { .. } => PART_END,
        _ => 0.0,
    }
}

/// Each entry's slot: its width and the room after it.
pub fn slots(entries: &[Entry]) -> Vec<f32> {
    entries
        .iter()
        .enumerate()
        .map(|(i, e)| e.width() + pad_after(e, entries.get(i + 1)))
        .collect()
}

/// A placed entry.
#[derive(Clone, Debug)]
pub struct Hit {
    pub index: usize,
    pub entry: Entry,
    pub rect: Bounds<Pixels>,
}

/// Lay `entries` out from `at` (the bar's top-left), centred vertically.
pub fn layout(entries: &[Entry], at: GPoint<Pixels>) -> Vec<Hit> {
    let slots = slots(entries);
    let mut x = f32::from(at.x) + 8.0;
    let cy = f32::from(at.y) + BAR_H / 2.0;
    let mut hits = Vec::with_capacity(entries.len());
    for (index, (entry, slot)) in entries.iter().zip(slots).enumerate() {
        let w = entry.width();
        hits.push(Hit {
            index,
            entry: entry.clone(),
            rect: Bounds::new(point(px(x), px(cy - CELL / 2.0)), size(px(w), px(CELL))),
        });
        x += slot;
    }
    hits
}

/// The entry under `at`, if any.
pub fn hit(hits: &[Hit], at: GPoint<Pixels>) -> Option<&Hit> {
    hits.iter().find(|h| h.rect.contains(&at))
}

/// Where a bar `size` big goes for the selection's screen box `sel`: centred
/// above it, below it when there is no room above, inside the canvas.
pub fn place(sel: Bounds<Pixels>, size: Size<Pixels>, canvas: Bounds<Pixels>) -> GPoint<Pixels> {
    let w = f32::from(size.width);
    let h = f32::from(size.height);
    let (sel_x, sel_y) = (f32::from(sel.origin.x), f32::from(sel.origin.y));
    let (sel_w, sel_h) = (f32::from(sel.size.width), f32::from(sel.size.height));
    let (canvas_x, canvas_y) = (f32::from(canvas.origin.x), f32::from(canvas.origin.y));
    let (canvas_w, canvas_h) = (f32::from(canvas.size.width), f32::from(canvas.size.height));
    let lo = canvas_x + w / 2.0 + 8.0;
    let hi = (canvas_x + canvas_w - w / 2.0 - 8.0).max(lo);
    let cx = (sel_x + sel_w / 2.0).clamp(lo, hi);
    let above = sel_y - 14.0 - h;
    let y = if above > canvas_y + 8.0 {
        above
    } else {
        (sel_y + sel_h + 14.0).min(canvas_y + canvas_h - h - 80.0)
    };
    point(px(cx - w / 2.0), px(y))
}

// ---------------------------------------------------------------------------
// Menus
// ---------------------------------------------------------------------------

/// Which menu an entry opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuKind {
    Shape,
    StickySize,
    Language,
    Mind,
    Tape,
    Stack,
    Cap(End),
    LineStyle,
}

/// One row of a menu.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuItem {
    pub label: &'static str,
    pub on: bool,
    /// The command it runs, or `None` where the entry needs a picker Spool
    /// does not have yet.
    pub command: Option<(&'static str, Value)>,
}

/// An open menu: its rows and where they came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub kind: MenuKind,
    pub items: Vec<MenuItem>,
}

/// The menu `entry` opens, if it opens one.
pub fn menu_kind(entry: &Entry) -> Option<MenuKind> {
    match entry {
        Entry::Shape(_) => Some(MenuKind::Shape),
        Entry::StickySize(_) => Some(MenuKind::StickySize),
        Entry::Language(_) => Some(MenuKind::Language),
        Entry::Mind(_) => Some(MenuKind::Mind),
        Entry::Tape(..) => Some(MenuKind::Tape),
        Entry::Stack(_) => Some(MenuKind::Stack),
        Entry::Cap(end, _) => Some(MenuKind::Cap(*end)),
        Entry::LineStyle { .. } => Some(MenuKind::LineStyle),
        Entry::Color(_)
        | Entry::TextSize(..)
        | Entry::Table
        | Entry::Routing(_)
        | Entry::OpenLink(_)
        | Entry::Crop(_) => None,
    }
}

/// The name a stack layout shows.
pub fn stack_label(layout: StackLayout) -> &'static str {
    match layout {
        StackLayout::Pile => "Piled",
        StackLayout::Fan => "Fan out",
    }
}

/// The name a sticky size shows (`None` when no entry has that size).
fn sticky_size_label(size: f64) -> &'static str {
    STICKY_SIZES
        .iter()
        .find(|(_, s)| (*s - size).abs() < 0.01)
        .map_or("Text size", |(name, _)| *name)
}

/// A stroke weight's name.
fn weight_label(weight: f64) -> &'static str {
    match weight as i32 {
        1 => "1 px",
        2 => "2 px",
        4 => "4 px",
        _ => "6 px",
    }
}

/// The menu `entry` opens, with its rows' state and commands read from `has`.
pub fn menu(entry: &Entry, has: &Has) -> Option<Menu> {
    let kind = menu_kind(entry)?;
    let items = match kind {
        MenuKind::Shape => BoardShape::ALL
            .into_iter()
            .map(|b| MenuItem {
                label: b.label(),
                on: has.shape == Some(b),
                command: Some(("board.setStyle", json!({"shape": b.id()}))),
            })
            .collect(),
        MenuKind::StickySize => STICKY_SIZES
            .into_iter()
            .map(|(label, value)| MenuItem {
                label,
                on: has.sticky.is_some_and(|s| (s - value).abs() < 0.01),
                command: Some(("board.setStyle", json!({"fontSize": value}))),
            })
            .collect(),
        MenuKind::Language => CodeLanguage::ALL
            .into_iter()
            .map(|l| MenuItem {
                label: l.label(),
                on: has.code == Some(l),
                command: Some(("board.setLanguage", json!({"language": l.id()}))),
            })
            .collect(),
        MenuKind::Mind => MindSides::ALL
            .into_iter()
            .map(|m| MenuItem {
                label: m.label(),
                on: has.mind == Some(m),
                command: Some(("board.mindMapLayout", json!({"layout": m.id()}))),
            })
            .collect(),
        MenuKind::Tape => {
            let (pattern, ids) = has.tape.as_ref()?;
            TapePattern::ALL
                .into_iter()
                .map(|t| MenuItem {
                    label: t.label(),
                    on: *pattern == t,
                    command: Some((
                        "board.setTapePattern",
                        json!({"ids": ids, "pattern": t.id()}),
                    )),
                })
                .chain([MenuItem {
                    label: "Image…",
                    on: *pattern == TapePattern::Image,
                    // A picture from a file needs a file picker.
                    command: None,
                }])
                .collect()
        }
        MenuKind::Stack => {
            let current = has.stack?;
            vec![
                MenuItem {
                    label: stack_label(StackLayout::Pile),
                    on: current == StackLayout::Pile,
                    command: Some((
                        "board.stackLayout",
                        json!({"layout": StackLayout::Pile.id()}),
                    )),
                },
                MenuItem {
                    label: stack_label(StackLayout::Fan),
                    on: current == StackLayout::Fan,
                    command: Some((
                        "board.stackLayout",
                        json!({"layout": StackLayout::Fan.id()}),
                    )),
                },
                MenuItem {
                    label: "Spread into a grid",
                    on: false,
                    command: Some(("board.spreadStack", json!({}))),
                },
            ]
        }
        MenuKind::Cap(end) => {
            let line = has.connector.as_ref()?;
            let current = match end {
                End::Start => line.start,
                End::End => line.end,
            };
            StrokeCap::ALL
                .into_iter()
                .map(|cap| MenuItem {
                    label: cap.label(),
                    on: cap == current,
                    command: Some((
                        "board.setStyle",
                        match end {
                            End::Start => json!({"startCap": cap}),
                            End::End => json!({"endCap": cap}),
                        },
                    )),
                })
                .collect()
        }
        MenuKind::LineStyle => {
            let line = has.connector.as_ref()?;
            let ids = &line.ids;
            let mut items = vec![
                MenuItem {
                    label: "Solid",
                    on: !line.dashed,
                    command: Some(("node.set", json!({"ids": ids, "dashes": []}))),
                },
                MenuItem {
                    label: "Dash",
                    on: line.dashed,
                    command: Some(("node.set", json!({"ids": ids, "dashes": DASHES}))),
                },
            ];
            for weight in WEIGHTS {
                items.push(MenuItem {
                    label: weight_label(weight),
                    on: (line.weight - weight).abs() < 0.01,
                    command: Some(("node.set", json!({"ids": ids, "strokeWeight": weight}))),
                });
            }
            items
        }
    };
    Some(Menu { kind, items })
}

/// The command a direct entry runs, if it runs one.
pub fn command(entry: &Entry, session: &Session) -> Option<(&'static str, Value)> {
    match entry {
        Entry::Color(name) => {
            let cell = figcraft_engine::board_table::active_cell(session);
            Some((
                "board.setColor",
                cell.map_or_else(
                    || json!({"color": name}),
                    |c| json!({"ids": [c], "color": name}),
                ),
            ))
        }
        Entry::TextSize(_, size) => Some(("board.setStyle", json!({"fontSize": size}))),
        Entry::Table => Some(("board.tableEdit", json!({}))),
        Entry::Routing(routing) => Some(("board.setStyle", json!({"style": routing.id()}))),
        Entry::OpenLink(id) => Some(("board.openLink", json!({"id": id}))),
        Entry::Crop(id) => Some(("image.crop", json!({"ids": [id]}))),
        Entry::Shape(_)
        | Entry::StickySize(_)
        | Entry::Language(_)
        | Entry::Mind(_)
        | Entry::Tape(..)
        | Entry::Stack(_)
        | Entry::Cap(..)
        | Entry::LineStyle { .. } => None,
    }
}

/// A menu's rows, under the entry they came from.
pub fn menu_layout(menu: &Menu, anchor: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
    let x = f32::from(anchor.origin.x);
    let y = f32::from(anchor.origin.y) + f32::from(anchor.size.height) + 6.0;
    menu.items
        .iter()
        .enumerate()
        .map(|(i, _)| {
            Bounds::new(
                point(px(x), px(y + i as f32 * MENU_ROW)),
                size(px(MENU_W), px(MENU_ROW)),
            )
        })
        .collect()
}

/// A menu's panel: its rows and a margin.
pub fn menu_panel(menu: &Menu, anchor: Bounds<Pixels>) -> Bounds<Pixels> {
    let x = f32::from(anchor.origin.x) - 4.0;
    let y = f32::from(anchor.origin.y) + f32::from(anchor.size.height) + 2.0;
    Bounds::new(
        point(px(x), px(y)),
        size(
            px(MENU_W + 8.0),
            px(menu.items.len() as f32 * MENU_ROW + 8.0),
        ),
    )
}

// ---------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------

fn clear() -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.0,
    }
}

fn surface() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().field))
}

fn border_colour() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().border))
}

fn ink_colour() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().text))
}

fn secondary() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().text_secondary))
}

fn hover_colour() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().hover))
}

fn accent() -> Hsla {
    Hsla::from(rgb(theme::tokens_now().accent))
}

fn shadow() -> Hsla {
    Hsla::from(rgb(0x000000)).alpha(0.18)
}

/// A board colour as GPUI sees it.
fn board_colour(name: &str) -> Hsla {
    BOARD_COLORS.iter().find(|(n, _)| *n == name).map_or_else(
        || Hsla::from(rgb(0xE3_E1_DD)),
        |(_, c)| {
            let [r, g, b, _] = c.to_rgba8();
            Hsla::from(rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32))
        },
    )
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What the layer remembers between frames.
pub struct BoardBarState {
    /// Where the canvas is: the layer's own bounds.
    pub viewport: Viewport,
    /// The open menu, if any.
    pub open: Option<MenuKind>,
}

impl Default for BoardBarState {
    fn default() -> Self {
        Self {
            viewport: Viewport::empty(),
            open: None,
        }
    }
}

/// What the layer reads from the session in one go.
struct Read {
    doc: Arc<Document>,
    selection: Vec<NodeId>,
    view: ViewState,
    board: bool,
}

/// The session's state, read once.
fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        doc: ds.doc.clone(),
        selection: ds.selection.clone(),
        view: ds.view.clone(),
        board: figcraft_engine::board::is_board(&ds.doc),
    })
}

/// The bar's rectangle, its placed entries, and the model they came from.
fn bar(read: &Read, viewport: Viewport) -> Option<(Bounds<Pixels>, Vec<Hit>, Has)> {
    if viewport.size.0 <= 0.0 || viewport.size.1 <= 0.0 {
        return None;
    }
    let has = has(&read.doc, &read.selection)?;
    let b = read.doc.bounds_of(&read.selection)?;
    let a = page_to_screen(&read.view, viewport, b.x0, b.y0);
    let c = page_to_screen(&read.view, viewport, b.x1, b.y1);
    let sel = Bounds::new(
        point(px(a.x.min(c.x)), px(a.y.min(c.y))),
        size(px((c.x - a.x).abs()), px((c.y - a.y).abs())),
    );
    let bar_size = size(px(has.width()), px(BAR_H));
    let at = place(sel, bar_size, viewport.bounds());
    let hits = layout(&entries(&has), at);
    Some((Bounds::new(at, bar_size), hits, has))
}

/// The board bar: the controls over a board's selection, and their menus.
pub struct BoardBarLayer {
    session: Rc<RefCell<Session>>,
    state: Rc<RefCell<BoardBarState>>,
}

impl BoardBarLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(session: Rc<RefCell<Session>>, state: Rc<RefCell<BoardBarState>>) -> Self {
        Self { session, state }
    }

    /// The layer's element: the bar, and the pointer handler.
    pub fn element(self) -> impl IntoElement {
        let down_session = Rc::clone(&self.session);
        let down_state = Rc::clone(&self.state);
        let prepaint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        let paint_state = Rc::clone(&self.state);
        div()
            .id("board-bar-layer")
            .debug_selector(|| "board-bar-layer".to_string())
            .absolute()
            .size_full()
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                on_mouse_down(&down_session, &down_state, event, window, cx);
            })
            .child(
                canvas(
                    move |bounds, _window, _app| {
                        prepaint_state.borrow_mut().viewport = Viewport::new(bounds);
                        bounds
                    },
                    move |_bounds, _prepainted, window, app| {
                        paint(&paint_session, &paint_state, window, app);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// Run an engine command. There is no other write path.
fn run(session: &Rc<RefCell<Session>>, id: &str, params: Value) {
    let mut session = session.borrow_mut();
    if let Err(error) = session.execute(id, &params) {
        eprintln!("spool_engine_command_failed id={id} error={error}");
    }
}

// --- the pointer -----------------------------------------------------------

fn on_mouse_down(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<BoardBarState>>,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(r) = read(session) else { return };
    if !r.board {
        return;
    }
    let (viewport, open) = {
        let state = state.borrow();
        (state.viewport, state.open)
    };
    let Some((_bar, hits, has)) = bar(&r, viewport) else {
        return;
    };
    let at = event.position;
    if let Some(kind) = open {
        let anchor = hits.iter().find(|h| menu_kind(&h.entry) == Some(kind));
        if let Some(hit) = anchor {
            if let Some(menu) = menu(&hit.entry, &has) {
                for (item, row) in menu.items.iter().zip(menu_layout(&menu, hit.rect)) {
                    if row.contains(&at) {
                        if let Some((id, params)) = &item.command {
                            run(session, id, params.clone());
                        }
                        state.borrow_mut().open = None;
                        cx.stop_propagation();
                        window.refresh();
                        return;
                    }
                }
            }
        }
        state.borrow_mut().open = None;
        window.refresh();
    }
    if let Some(hit) = hit(&hits, at) {
        if let Some(kind) = menu_kind(&hit.entry) {
            let mut s = state.borrow_mut();
            s.open = if open == Some(kind) { None } else { Some(kind) };
            drop(s);
            cx.stop_propagation();
            window.refresh();
            return;
        }
        let command = {
            let session = session.borrow();
            command(&hit.entry, &session)
        };
        if let Some((id, params)) = command {
            run(session, id, params);
            cx.stop_propagation();
            window.refresh();
        }
    }
}

// --- the picture -----------------------------------------------------------

fn paint(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<BoardBarState>>,
    window: &mut Window,
    app: &mut App,
) {
    let Some(r) = read(session) else { return };
    if !r.board {
        return;
    }
    let (viewport, open) = {
        let state = state.borrow();
        (state.viewport, state.open)
    };
    let Some((bar_rect, hits, has)) = bar(&r, viewport) else {
        return;
    };
    let hover = window.mouse_position();
    let mut p = BarPainter { window, app };
    p.fill(
        Bounds::new(
            point(
                px(f32::from(bar_rect.origin.x)),
                px(f32::from(bar_rect.origin.y) + 1.0),
            ),
            bar_rect.size,
        ),
        BAR_RADIUS + 1.0,
        shadow(),
    );
    p.fill(bar_rect, BAR_RADIUS, surface());
    p.stroke(bar_rect, BAR_RADIUS, border_colour());
    for hit in &hits {
        draw_entry(&mut p, hit, hover, open);
    }
    if let Some(kind) = open {
        if let Some(hit) = hits.iter().find(|h| menu_kind(&h.entry) == Some(kind)) {
            if let Some(menu) = menu(&hit.entry, &has) {
                draw_menu(&mut p, &menu, hit.rect, hover);
            }
        }
    }
}

/// The bar's and menus' painter: window coordinates in, GPUI primitives out.
///
/// Shared with the board's other overlays (the connect handles and picker), so
/// a glyph is drawn the same way wherever it appears.
pub(crate) struct BarPainter<'a> {
    window: &'a mut Window,
    app: &'a mut App,
}

impl<'a> BarPainter<'a> {
    /// A painter over the window, for the text it shapes.
    pub(crate) fn new(window: &'a mut Window, app: &'a mut App) -> Self {
        Self { window, app }
    }

    /// A rounded rectangle in `fill`.
    pub(crate) fn fill(&mut self, bounds: Bounds<Pixels>, radius: f32, fill: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: Corners::all(px(radius)),
            background: fill.into(),
            border_widths: Default::default(),
            border_color: clear(),
            border_style: Default::default(),
        });
    }

    /// A rounded rectangle's outline.
    pub(crate) fn stroke(&mut self, bounds: Bounds<Pixels>, radius: f32, colour: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: Corners::all(px(radius)),
            background: clear().into(),
            border_widths: Edges::all(px(1.0)),
            border_color: colour,
            border_style: Default::default(),
        });
    }

    /// A line through two window points.
    pub(crate) fn line(&mut self, a: GPoint<f32>, b: GPoint<f32>, width: f32, colour: Hsla) {
        let mut path = PathBuilder::stroke(px(width));
        path.move_to(px_point(a));
        path.line_to(px_point(b));
        if let Ok(p) = path.build() {
            self.window.paint_path(p, colour);
        }
    }

    /// A filled circle.
    pub(crate) fn circle(&mut self, c: GPoint<f32>, radius: f32, fill: Hsla) {
        self.fill(
            Bounds::new(
                point(px(c.x - radius), px(c.y - radius)),
                size(px(radius * 2.0), px(radius * 2.0)),
            ),
            radius,
            fill,
        );
    }

    /// Text with its top-left at `at`.
    fn text(&mut self, text: &str, at: GPoint<f32>, size: f32, ink: Hsla) {
        let run = TextRun {
            len: text.len(),
            font: self.window.text_style().font(),
            color: ink,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = self.window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            px(size),
            &[run],
            None,
        );
        let _ = line.paint(
            point(px(at.x), px(at.y)),
            px(size * 1.2),
            TextAlign::Left,
            None,
            self.window,
            self.app,
        );
    }

    /// Text centred in `centre`.
    fn text_centered(&mut self, text: &str, centre: GPoint<f32>, size: f32, ink: Hsla) {
        let run = TextRun {
            len: text.len(),
            font: self.window.text_style().font(),
            color: ink,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = self.window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            px(size),
            &[run],
            None,
        );
        let w = f32::from(line.width());
        let _ = line.paint(
            point(px(centre.x - w / 2.0), px(centre.y - size * 0.6)),
            px(size * 1.2),
            TextAlign::Left,
            None,
            self.window,
            self.app,
        );
    }

    /// Text with its left edge 10 in from `row`'s left, centred vertically.
    fn text_row(&mut self, text: &str, row: Bounds<Pixels>, size: f32, ink: Hsla) {
        let at = point(
            f32::from(row.origin.x) + 10.0,
            f32::from(row.origin.y) + (f32::from(row.size.height) - size) / 2.0,
        );
        self.text(text, at, size, ink);
    }

    /// A chevron pointing down-right at `at`.
    fn chevron(&mut self, at: GPoint<f32>, ink: Hsla) {
        self.line(
            point(at.x - 3.0, at.y - 2.0),
            point(at.x, at.y + 2.0),
            1.2,
            ink,
        );
        self.line(
            point(at.x, at.y + 2.0),
            point(at.x + 3.0, at.y - 2.0),
            1.2,
            ink,
        );
    }

    /// A small shape glyph.
    pub(crate) fn shape_art(&mut self, rect: Bounds<Pixels>, shape: BoardShape, ink: Hsla) {
        let c = centre(rect);
        let half = 7.0;
        let (l, r, t, b) = (c.x - half, c.x + half, c.y - half, c.y + half);
        match shape {
            BoardShape::Ellipse => self.circle(c, half, ink),
            BoardShape::Diamond => {
                self.line(point(c.x, t), point(r, c.y), 1.2, ink);
                self.line(point(r, c.y), point(c.x, b), 1.2, ink);
                self.line(point(c.x, b), point(l, c.y), 1.2, ink);
                self.line(point(l, c.y), point(c.x, t), 1.2, ink);
            }
            BoardShape::Triangle => {
                self.line(point(c.x, t), point(r, b), 1.2, ink);
                self.line(point(r, b), point(l, b), 1.2, ink);
                self.line(point(l, b), point(c.x, t), 1.2, ink);
            }
            BoardShape::TriangleDown => {
                self.line(point(l, t), point(r, t), 1.2, ink);
                self.line(point(r, t), point(c.x, b), 1.2, ink);
                self.line(point(c.x, b), point(l, t), 1.2, ink);
            }
            _ => self.stroke(
                Bounds::new(point(px(l), px(t)), size(px(half * 2.0), px(half * 2.0))),
                3.0,
                ink,
            ),
        }
    }

    /// A routing glyph: straight, elbow or a curve.
    pub(crate) fn routing_art(&mut self, rect: Bounds<Pixels>, routing: Routing, ink: Hsla) {
        let c = centre(rect);
        let (x0, x1, y) = (c.x - 7.0, c.x + 7.0, c.y);
        match routing {
            Routing::Straight => self.line(point(x0, y), point(x1, y), 1.5, ink),
            Routing::Elbow => {
                self.line(point(x0, y), point(c.x, y), 1.5, ink);
                self.line(point(c.x, y), point(c.x, y + 5.0), 1.5, ink);
                self.line(point(c.x, y + 5.0), point(x1, y + 5.0), 1.5, ink);
            }
            Routing::Curved => {
                let mut prev = point(x0, y);
                for i in 1..=8 {
                    let t = i as f32 / 8.0;
                    let next = point(
                        x0 + (x1 - x0) * t,
                        y + (t * std::f32::consts::PI).sin() * 5.0,
                    );
                    self.line(prev, next, 1.5, ink);
                    prev = next;
                }
            }
        }
    }

    /// A start or end point glyph.
    fn cap_art(&mut self, rect: Bounds<Pixels>, end: End, cap: StrokeCap, ink: Hsla) {
        let c = centre(rect);
        let (x0, x1) = match end {
            End::Start => (c.x - 8.0, c.x + 6.0),
            End::End => (c.x - 6.0, c.x + 8.0),
        };
        self.line(point(x0, c.y), point(x1, c.y), 1.5, ink);
        let tip = match end {
            End::Start => point(x0, c.y),
            End::End => point(x1, c.y),
        };
        let dir = match end {
            End::Start => -1.0,
            End::End => 1.0,
        };
        match cap {
            StrokeCap::None => {}
            StrokeCap::Round => self.circle(tip, 2.5, ink),
            StrokeCap::Square => self.fill(
                Bounds::new(
                    point(px(tip.x - 2.5), px(tip.y - 2.5)),
                    size(px(5.0), px(5.0)),
                ),
                0.0,
                ink,
            ),
            _ => {
                self.line(tip, point(tip.x - dir * 5.0, tip.y - 3.0), 1.2, ink);
                self.line(tip, point(tip.x - dir * 5.0, tip.y + 3.0), 1.2, ink);
            }
        }
    }

    /// A strip of tape with its pattern.
    fn tape_art(&mut self, rect: Bounds<Pixels>, pattern: TapePattern, ink: Hsla) {
        let c = centre(rect);
        let (x, w) = (
            f32::from(rect.origin.x) + 4.0,
            f32::from(rect.size.width) - 8.0,
        );
        let strip = Bounds::new(point(px(x), px(c.y - 5.0)), size(px(w), px(10.0)));
        match pattern {
            TapePattern::Stripes => {
                let mut i = 0;
                while i as f32 * 6.0 < w {
                    let at = x + i as f32 * 6.0;
                    self.line(point(at, c.y - 5.0), point(at + 3.0, c.y + 5.0), 1.0, ink);
                    i += 1;
                }
            }
            TapePattern::Dots => {
                let mut i = 0;
                while i as f32 * 6.0 < w {
                    self.circle(point(x + 3.0 + i as f32 * 6.0, c.y), 1.0, ink);
                    i += 1;
                }
            }
            TapePattern::Grid => {
                self.line(point(x, c.y), point(x + w, c.y), 1.0, ink);
                let mut i = 0;
                while i as f32 * 6.0 < w {
                    let at = x + i as f32 * 6.0;
                    self.line(point(at, c.y - 5.0), point(at, c.y + 5.0), 1.0, ink);
                    i += 1;
                }
            }
            TapePattern::Plain | TapePattern::Image => {}
        }
        self.stroke(strip, 1.0, ink);
    }

    /// A line `weight` thick, dashed or not, across `rect`.
    fn line_art(&mut self, rect: Bounds<Pixels>, weight: f64, dashed: bool) {
        let c = centre(rect);
        let (x0, x1) = (c.x - 10.0, c.x + 10.0);
        let w = (weight as f32).clamp(1.0, 5.0);
        if dashed {
            let mut x = x0;
            while x < x1 {
                self.line(point(x, c.y), point((x + 4.0).min(x1), c.y), w, secondary());
                x += 7.0;
            }
        } else {
            self.line(point(x0, c.y), point(x1, c.y), w, secondary());
        }
    }
}

/// A rectangle's centre, as floats.
fn centre(r: Bounds<Pixels>) -> GPoint<f32> {
    point(
        f32::from(r.origin.x) + f32::from(r.size.width) / 2.0,
        f32::from(r.origin.y) + f32::from(r.size.height) / 2.0,
    )
}

/// The chevron's place at a control's right edge.
fn right_chevron(rect: Bounds<Pixels>) -> GPoint<f32> {
    point(
        f32::from(rect.origin.x) + f32::from(rect.size.width) - 8.0,
        f32::from(rect.origin.y) + f32::from(rect.size.height) / 2.0,
    )
}

/// Draw one control.
fn draw_entry(p: &mut BarPainter, hit: &Hit, hover: GPoint<Pixels>, open: Option<MenuKind>) {
    let rect = hit.rect;
    let is_open = open.is_some() && menu_kind(&hit.entry) == open;
    let lit = rect.contains(&hover) || is_open;
    if lit && !matches!(hit.entry, Entry::Color(_)) {
        p.fill(rect, 5.0, hover_colour());
    }
    let c = centre(rect);
    let ink = if lit { accent() } else { ink_colour() };
    match &hit.entry {
        Entry::Color(name) => {
            let swatch = Bounds::new(
                point(px(c.x - SWATCH / 2.0), px(c.y - SWATCH / 2.0)),
                size(px(SWATCH), px(SWATCH)),
            );
            p.fill(swatch, 4.0, board_colour(name));
            p.stroke(swatch, 4.0, border_colour());
        }
        Entry::Shape(shape) => {
            p.shape_art(rect, *shape, ink);
            p.chevron(right_chevron(rect), secondary());
        }
        Entry::TextSize(label, _) => p.text_centered(label, c, 11.0, ink),
        Entry::StickySize(size) => {
            p.text_row(sticky_size_label(*size), rect, 11.0, ink);
            p.chevron(right_chevron(rect), secondary());
        }
        Entry::Table => p.text_centered("Table", c, 11.0, ink),
        Entry::Language(language) => {
            p.text_row(language.label(), rect, 11.0, ink);
            p.chevron(right_chevron(rect), secondary());
        }
        Entry::Mind(sides) => {
            p.text_row(sides.label(), rect, 11.0, ink);
            p.chevron(right_chevron(rect), secondary());
        }
        Entry::Tape(pattern, _) => {
            p.tape_art(rect, *pattern, ink);
            p.chevron(right_chevron(rect), secondary());
        }
        Entry::Stack(layout) => {
            p.text_row(stack_label(*layout), rect, 11.0, ink);
            p.chevron(right_chevron(rect), secondary());
        }
        Entry::Routing(routing) => p.routing_art(rect, *routing, ink),
        Entry::Cap(end, cap) => {
            p.cap_art(rect, *end, *cap, ink);
            p.chevron(right_chevron(rect), secondary());
        }
        Entry::LineStyle { weight, dashed } => {
            p.line_art(rect, *weight, *dashed);
            p.chevron(right_chevron(rect), secondary());
        }
        Entry::OpenLink(_) => p.text_centered("Open link", c, 11.0, ink),
        Entry::Crop(_) => p.text_centered("Crop image", c, 11.0, ink),
    }
}

/// Draw an open menu.
fn draw_menu(p: &mut BarPainter, menu: &Menu, anchor: Bounds<Pixels>, hover: GPoint<Pixels>) {
    let panel = menu_panel(menu, anchor);
    p.fill(panel, 8.0, surface());
    p.stroke(panel, 8.0, border_colour());
    for (item, row) in menu.items.iter().zip(menu_layout(menu, anchor)) {
        if row.contains(&hover) {
            p.fill(row, 5.0, hover_colour());
        }
        let ink = if item.on { accent() } else { ink_colour() };
        p.text_row(item.label, row, 11.0, ink);
        if item.on {
            let c = centre(row);
            p.circle(
                point(
                    f32::from(row.origin.x) + f32::from(row.size.width) - 12.0,
                    c.y,
                ),
                2.5,
                accent(),
            );
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// A model with a connector, a tape and a stack: the menus that need one
    /// of them have something to show.
    fn full_has() -> Has {
        Has {
            connector: Some(Line {
                start: StrokeCap::Round,
                end: StrokeCap::TriangleArrow,
                weight: 2.0,
                dashed: true,
                branch: false,
                start_right: false,
                ids: vec![NodeId(3)],
            }),
            tape: Some((TapePattern::Stripes, vec![NodeId(4)])),
            stack: Some(StackLayout::Pile),
            ..Has::default()
        }
    }

    // --- the model ---------------------------------------------------------

    #[test]
    fn the_width_is_the_entries_and_their_padding() {
        let has = Has {
            color: true,
            shape: Some(BoardShape::Rectangle),
            text: true,
            ..Has::default()
        };
        let entries = entries(&has);
        let expected = 8.0 + slots(&entries).into_iter().sum::<f32>();
        assert_eq!(has.width(), expected);
        assert!(has.width() > entries[0].width());
    }

    #[test]
    fn a_colour_only_bar_is_the_swatches_and_their_padding() {
        let has = Has {
            color: true,
            ..Has::default()
        };
        assert_eq!(has.width(), 8.0 + COLOR_PART_W);
    }

    #[test]
    fn an_empty_selection_has_nothing() {
        let doc = Document::new("Project");
        assert!(has(&doc, &[]).is_none());
    }

    // --- placement ---------------------------------------------------------

    #[test]
    fn the_bar_sits_above_the_selection_and_below_when_there_is_no_room() {
        let canvas = Bounds::new(point(px(0.0), px(0.0)), size(px(1000.0), px(800.0)));
        let bar_size = size(px(300.0), px(BAR_H));

        let sel = Bounds::new(point(px(400.0), px(300.0)), size(px(200.0), px(150.0)));
        let at = place(sel, bar_size, canvas);
        assert_eq!(f32::from(at.y), 300.0 - 14.0 - BAR_H, "above the selection");
        assert_eq!(f32::from(at.x), 350.0, "centred on it");

        let top = Bounds::new(point(px(400.0), px(0.0)), size(px(200.0), px(50.0)));
        let at = place(top, bar_size, canvas);
        assert_eq!(
            f32::from(at.y),
            50.0 + 14.0,
            "below when there is no room above"
        );
    }

    #[test]
    fn the_bar_is_kept_inside_the_canvas() {
        let canvas = Bounds::new(point(px(0.0), px(0.0)), size(px(1000.0), px(800.0)));
        let bar_size = size(px(300.0), px(BAR_H));
        let right = Bounds::new(point(px(900.0), px(300.0)), size(px(50.0), px(50.0)));
        let at = place(right, bar_size, canvas);
        // Its centre is kept clear of the right edge; `at` is its left edge.
        assert_eq!(f32::from(at.x), 1000.0 - 300.0 - 8.0);
        assert!(f32::from(at.x) >= 8.0);
    }

    // --- layout and hit-testing -------------------------------------------

    #[test]
    fn a_pointer_hits_the_entry_it_is_over() {
        let entries = entries(&Has {
            color: true,
            ..Has::default()
        });
        let hits = layout(&entries, point(px(100.0), px(50.0)));
        let first = &hits[0];
        // Entries start 8 in from the bar's left and are centred vertically.
        let at = point(px(108.0), px(70.0));
        assert!(first.rect.contains(&at));
        assert_eq!(hit(&hits, at).map(|h| h.index), Some(0));
        assert!(
            hit(&hits, point(px(100.0), px(70.0))).is_none(),
            "the bar's own margin is not an entry"
        );
    }

    #[test]
    fn entries_do_not_overlap() {
        let has = full_has();
        let hits = layout(&entries(&has), point(px(0.0), px(0.0)));
        for pair in hits.windows(2) {
            assert!(
                pair[0].rect.origin.x + pair[0].rect.size.width <= pair[1].rect.origin.x,
                "{:?} overlaps {:?}",
                pair[0].entry,
                pair[1].entry
            );
        }
    }

    // --- the commands ------------------------------------------------------

    #[test]
    fn every_entry_runs_a_command_or_opens_a_menu() {
        let session = Session::with_document(Document::new("Project"));
        let has = full_has();
        let entries = [
            Entry::Color("yellow"),
            Entry::Shape(BoardShape::Rectangle),
            Entry::TextSize("M", 16.0),
            Entry::StickySize(24.0),
            Entry::Table,
            Entry::Language(CodeLanguage::Rust),
            Entry::Mind(MindSides::Both),
            Entry::Tape(TapePattern::Stripes, vec![NodeId(4)]),
            Entry::Stack(StackLayout::Pile),
            Entry::Routing(Routing::Elbow),
            Entry::Cap(End::Start, StrokeCap::Round),
            Entry::LineStyle {
                weight: 2.0,
                dashed: false,
            },
            Entry::OpenLink(NodeId(1)),
            Entry::Crop(NodeId(2)),
        ];
        for entry in &entries {
            let direct = command(entry, &session);
            let opened = menu(entry, &has);
            assert!(
                direct.is_some() || opened.is_some(),
                "{entry:?} does nothing"
            );
            assert!(
                direct.is_none() || opened.is_none(),
                "{entry:?} both runs and opens a menu"
            );
        }
    }

    #[test]
    fn a_colour_sets_the_board_colour() {
        let session = Session::with_document(Document::new("Project"));
        let (id, params) = command(&Entry::Color("pink"), &session).expect("a colour command");
        assert_eq!(id, "board.setColor");
        assert_eq!(params, json!({"color": "pink"}));
    }

    #[test]
    fn the_shape_menu_sets_the_shape() {
        let has = Has {
            shape: Some(BoardShape::Ellipse),
            ..Has::default()
        };
        let menu = menu(&Entry::Shape(BoardShape::Ellipse), &has).expect("a shape menu");
        assert_eq!(menu.items.len(), BoardShape::ALL.len());
        let ellipse = menu
            .items
            .iter()
            .find(|i| i.label == "Ellipse")
            .expect("ellipse");
        assert!(ellipse.on);
        let (id, params) = ellipse.command.as_ref().expect("a command");
        assert_eq!(*id, "board.setStyle");
        assert_eq!(params["shape"], json!("ellipse"));
    }

    #[test]
    fn the_line_style_menu_sets_dashes_and_weight() {
        let has = full_has();
        let menu = menu(
            &Entry::LineStyle {
                weight: 2.0,
                dashed: true,
            },
            &has,
        )
        .expect("a line style menu");
        assert!(menu.items.iter().any(|i| i.on && i.label == "Dash"));
        let weight = menu
            .items
            .iter()
            .find(|i| i.on && i.label == "2 px")
            .expect("the current weight");
        let (id, params) = weight.command.as_ref().expect("a command");
        assert_eq!(*id, "node.set");
        assert_eq!(params["strokeWeight"], json!(2.0));
    }

    #[test]
    fn the_cap_menu_sets_the_end_it_is_for() {
        let has = full_has();
        let menu = menu(&Entry::Cap(End::End, StrokeCap::TriangleArrow), &has).expect("a cap menu");
        let arrow = menu
            .items
            .iter()
            .find(|i| i.on && i.label == "Triangle arrow")
            .expect("the arrow");
        let (id, params) = arrow.command.as_ref().expect("a command");
        assert_eq!(*id, "board.setStyle");
        assert!(
            params.get("endCap").is_some(),
            "the end, not the start: {params}"
        );
        assert!(params.get("startCap").is_none());
    }

    // --- the menu's place --------------------------------------------------

    #[test]
    fn the_menu_rows_sit_under_the_entry() {
        let menu = Menu {
            kind: MenuKind::Shape,
            items: vec![
                MenuItem {
                    label: "Rectangle",
                    on: true,
                    command: None,
                },
                MenuItem {
                    label: "Ellipse",
                    on: false,
                    command: None,
                },
            ],
        };
        let anchor = Bounds::new(point(px(100.0), px(200.0)), size(px(52.0), px(CELL)));
        let rows = menu_layout(&menu, anchor);
        assert_eq!(rows.len(), 2);
        assert_eq!(f32::from(rows[0].origin.y), 200.0 + CELL + 6.0);
        assert_eq!(f32::from(rows[1].origin.y), 200.0 + CELL + 6.0 + MENU_ROW);
        let panel = menu_panel(&menu, anchor);
        assert!(panel.contains(&rows[0].origin));
        assert!(panel.contains(&rows[1].origin));
    }
}
