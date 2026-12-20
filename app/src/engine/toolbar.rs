//! The toolbar: figcraft's floating tool pill, ported to GPUI.
//!
//! Ported from `vendor/figcraft/crates/ui-egui/src/toolbar.rs`. What was carried over, and how:
//!
//! | figcraft (egui) | here (GPUI) |
//! |---|---|
//! | `Group` / `GROUPS` / `DEV_GROUPS` / `DRAW_GROUPS` / `BOARD_GROUPS` | [`Group`] and the same statics, tool lists in engine [`ToolId`] order |
//! | `Group::has_flyout`, `remembered` (egui temp data) | [`Group::has_flyout`], [`ToolbarState::remember`] / [`ToolbarState::shown`] |
//! | `choose` → `app.run("tool.set", …)` | [`tool_command`] |
//! | `tool_cell`'s active/hover tint | [`Toolbar::tool_button`] |
//! | `flyout` / `flyout_caret` | [`Toolbar::flyout`] / [`Toolbar::flyout_caret`] |
//! | `main_toolbar`'s mode switcher and Actions button | [`Toolbar::mode_switcher`] / [`Toolbar::actions_button`] |
//! | `icons::paint` (egui primitives) | [`ToolMark`] — the same 16×16 grid, emitted as SVG |
//!
//! Everything that changes the document goes through the engine's `tool.set` command, built by
//! [`tool_command`] and run by whichever [`ToolbarHost`] the shell installs. The toolbar keeps
//! only what is genuinely the editor's: which tool each group last showed, what is hovered, and
//! which flyout is open. It holds no copy of the active tool or of the document.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use figcraft_engine::keymap::{display, Platform};
use figcraft_engine::ToolId;
use gpui::{
    div, prelude::FluentBuilder as _, px, rgb, svg, ClickEvent, Context, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Svg,
    Window,
};
use serde_json::{json, Value};

use super::widget_board_picker::{self, BoardChoice, BoardPickerHost, BoardPickerState};

use crate::theme;

// ---------------------------------------------------------------------------
// Layout constants (figcraft's toolbar grid)
// ---------------------------------------------------------------------------

/// A toolbar button's size: the cell everything in the pill is placed on.
pub const TOOL_CELL: f32 = 32.0;
/// The pill's left and right padding.
pub const PAD: f32 = 8.0;
/// Between the pill's top-level items.
pub const GAP: f32 = 8.0;
/// The extra space between two parts of a pill (with a `GAP` after it).
pub const DIVIDER: f32 = 1.0;
/// The pill's height.
pub const PILL_H: f32 = 48.0;
/// Every mark in the toolbar row is painted in a box this size, so they share one optical size.
pub const GLYPH: f32 = 18.0;
/// The flyout carets: smaller than the marks.
pub const CARET: f32 = 14.0;
/// A flyout caret's button: wide enough to hit, a little clear of its tool's.
pub const FLYOUT_W: f32 = 16.0;
/// Between a tool and its flyout caret.
pub const FLYOUT_GAP: f32 = 2.0;
/// The mode switcher's marks: smaller than the tools'.
pub const MODE_GLYPH: f32 = 14.0;
/// A flyout's width and item height.
pub const MENU_W: f32 = 220.0;
pub const MENU_ITEM_H: f32 = 32.0;

// ---------------------------------------------------------------------------
// Groups
// ---------------------------------------------------------------------------

/// The choices a board tool's flyout shows instead of more tools.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Options {
    #[default]
    None,
    Colors,
    Shapes,
    Stamps,
    Tapes,
}

/// One toolbar group: a tool button, a flyout caret, and the tools behind it.
#[derive(Clone, Copy, Debug)]
pub struct Group {
    /// Stable key: what a flyout is remembered by.
    pub key: &'static str,
    /// The flyout button's name for screen readers.
    pub name: &'static str,
    /// The tools in the group. The first is the default when none is remembered.
    pub tools: &'static [ToolId],
    /// What a one-tool group's flyout offers instead of tools (boards: colours, shapes, stamps).
    pub options: Options,
    /// Drawn as a picture of its tool standing in the pill (Draw mode's Pen and Pencil).
    pub stand: bool,
}

impl Group {
    const fn new(
        key: &'static str,
        name: &'static str,
        tools: &'static [ToolId],
        options: Options,
        stand: bool,
    ) -> Group {
        Group {
            key,
            name,
            tools,
            options,
            stand,
        }
    }

    /// A group of tools, behind a flyout when it has more than one.
    pub const fn tools(key: &'static str, name: &'static str, tools: &'static [ToolId]) -> Group {
        Group::new(key, name, tools, Options::None, false)
    }

    /// A one-tool group drawn as its tool standing in the pill, its point up.
    pub const fn standing(
        key: &'static str,
        name: &'static str,
        tools: &'static [ToolId],
    ) -> Group {
        Group::new(key, name, tools, Options::None, true)
    }

    /// A one-tool group whose flyout offers `options` (a board's colours, shapes, stamps, tape).
    pub const fn with_options(
        key: &'static str,
        name: &'static str,
        tools: &'static [ToolId],
        options: Options,
    ) -> Group {
        Group::new(key, name, tools, options, false)
    }

    /// Whether the group has a caret and a flyout: more than one tool, or options to pick.
    pub fn has_flyout(&self) -> bool {
        self.tools.len() > 1 || self.options != Options::None
    }

    /// The group's first tool, or `Move` when it lists none.
    pub fn first(&self) -> ToolId {
        self.tools.first().copied().unwrap_or(ToolId::Move)
    }
}

const MOVE: Group = Group::tools(
    "move",
    "Move tools",
    &[ToolId::Move, ToolId::Hand, ToolId::Scale],
);
const FRAME: Group = Group::tools(
    "frame",
    "Frame tools",
    &[ToolId::Frame, ToolId::Section, ToolId::Slice],
);
const SHAPE: Group = Group::tools(
    "shape",
    "Shape tools",
    &[
        ToolId::Rectangle,
        ToolId::Line,
        ToolId::Arrow,
        ToolId::Ellipse,
        ToolId::Polygon,
        ToolId::Star,
    ],
);
const PEN: Group = Group::tools(
    "pen",
    "Drawing tools",
    &[ToolId::Pen, ToolId::Pencil, ToolId::ShapeBuilder],
);
const TEXT: Group = Group::tools(
    "text",
    "Text",
    &[ToolId::Text, ToolId::TextOnPath, ToolId::Document],
);
const COMMENT: Group = Group::tools("comment", "Comment", &[ToolId::Comment]);

/// The design file's toolbar.
pub const GROUPS: &[Group] = &[MOVE, FRAME, SHAPE, PEN, TEXT, COMMENT];

/// Developer Mode's toolbar: the design file's, with the Annotation tool after Comment.
pub const DEV_GROUPS: &[Group] = &[
    MOVE,
    FRAME,
    SHAPE,
    PEN,
    TEXT,
    COMMENT,
    Group::tools("annotation", "Annotation", &[ToolId::Annotation]),
];

/// Draw mode's toolbar: the drawing tools each a button of their own right after Move, drawn as
/// the tools themselves standing in the pill.
pub const DRAW_GROUPS: &[Group] = &[
    MOVE,
    Group::standing("draw_pen", "Pen", &[ToolId::Pen]),
    Group::standing("draw_pencil", "Pencil", &[ToolId::Pencil]),
    FRAME,
    SHAPE,
    TEXT,
    COMMENT,
];

/// A board's toolbar: moving around, ink, stickies, shapes, connectors, text and code, sections,
/// stamps, tape.
pub const BOARD_GROUPS: &[Group] = &[
    Group::tools("bmove", "Move tools", &[ToolId::Move, ToolId::Hand]),
    Group::tools(
        "ink",
        "Drawing tools",
        &[
            ToolId::Marker,
            ToolId::Highlighter,
            ToolId::Eraser,
            ToolId::InkLasso,
        ],
    ),
    Group::with_options(
        "sticky",
        "Sticky note colors",
        &[ToolId::Sticky],
        Options::Colors,
    ),
    Group::with_options(
        "bshape",
        "Shapes",
        &[ToolId::BoardShape, ToolId::MindMap],
        Options::Shapes,
    ),
    Group::tools("connector", "Connector", &[ToolId::Connector]),
    // Its own key: a design file's text group remembers other tools.
    Group::tools("btext", "Text tools", &[ToolId::Text, ToolId::CodeBlock]),
    Group::tools("section", "Section", &[ToolId::Section]),
    Group::with_options("stamp", "Stamps", &[ToolId::Stamp], Options::Stamps),
    Group::with_options(
        "tape",
        "Washi tape patterns",
        &[ToolId::Tape],
        Options::Tapes,
    ),
    Group::tools("comment", "Comment", &[ToolId::Comment]),
];

/// What kind of file and mode the toolbar is drawn for. The one input to [`groups_for`] and
/// [`tool_enabled`], so the shell and the tests ask the same question.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ToolbarContext {
    pub board: bool,
    pub dev_mode: bool,
    pub draw_mode: bool,
}

impl ToolbarContext {
    pub const DESIGN: ToolbarContext = ToolbarContext {
        board: false,
        dev_mode: false,
        draw_mode: false,
    };

    pub const BOARD: ToolbarContext = ToolbarContext {
        board: true,
        dev_mode: false,
        draw_mode: false,
    };
}

/// The main toolbar's tool groups for the active file and mode. figcraft's `groups_for`.
pub fn groups_for(context: ToolbarContext) -> &'static [Group] {
    if context.board {
        BOARD_GROUPS
    } else if context.draw_mode {
        DRAW_GROUPS
    } else if context.dev_mode {
        DEV_GROUPS
    } else {
        GROUPS
    }
}

/// Whether `tool` belongs to the toolbar for `context`: a board tool isn't offered in a design
/// file, and a design tool isn't offered on a board.
///
/// Developer Mode is not a third file kind: it shows the design file's groups plus Annotation,
/// and a tool that edits leaves Developer Mode for the design when chosen (figcraft's `choose`).
pub fn tool_enabled(tool: ToolId, context: ToolbarContext) -> bool {
    if context.board {
        BOARD_GROUPS.iter().any(|g| g.tools.contains(&tool))
    } else if context.draw_mode {
        DRAW_GROUPS.iter().any(|g| g.tools.contains(&tool))
    } else {
        !tool.on_boards()
    }
}

// ---------------------------------------------------------------------------
// Commands and hints
// ---------------------------------------------------------------------------

/// The command a tool button runs: the engine's `tool.set`, with the tool's own id.
///
/// One builder for every button, so a button can't drift from the command surface. figcraft's
/// `choose` also leaves Developer Mode first for a tool that edits; that decision belongs to the
/// host, which knows the mode, and [`ToolbarHost::set_tool`] is where it happens.
pub fn tool_command(tool: ToolId) -> (&'static str, Value) {
    ("tool.set", json!({ "tool": tool.id() }))
}

/// A shortcut as the toolbar shows it: "Shift+Cmd+K" → "⇧⌘K" on macOS, "Ctrl+Shift+K"
/// elsewhere. figcraft's `pretty_shortcut`.
pub fn pretty_shortcut(spec: &str) -> String {
    display(spec, Platform::current())
}

/// The tooltip under a tool button: its label and, when it has one, its shortcut.
pub fn tooltip(tool: ToolId) -> String {
    let shortcut = tool.shortcut();
    if shortcut.is_empty() {
        tool.label().to_string()
    } else {
        format!("{}  {}", tool.label(), pretty_shortcut(shortcut))
    }
}

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

/// The toolbar's own state: which flyout is open, and which tool each group last showed.
/// figcraft keeps the last one in egui temp data; it is a field here, because the toolbar is a
/// view rather than a stateless `show_*` function.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolbarState {
    pub open: Option<&'static str>,
    remembered: HashMap<&'static str, ToolId>,
}

impl ToolbarState {
    /// Open `key`'s flyout, or close it when it is already open.
    pub fn toggle_group(&mut self, key: &'static str) {
        self.open = if self.open == Some(key) {
            None
        } else {
            Some(key)
        };
    }

    pub fn close_group(&mut self) {
        self.open = None;
    }

    pub fn is_open(&self, key: &str) -> bool {
        self.open == Some(key)
    }

    /// Remember `tool` as `key`'s group's last choice, if the group has it.
    pub fn remember(&mut self, group: &Group, tool: ToolId) {
        if group.tools.contains(&tool) {
            self.remembered.insert(group.key, tool);
        }
    }

    /// The tool `group` last showed, falling back to its first.
    pub fn remembered(&self, group: &Group) -> ToolId {
        self.remembered
            .get(group.key)
            .copied()
            .filter(|t| group.tools.contains(t))
            .unwrap_or_else(|| group.first())
    }

    /// The tool on `group`'s button: the active tool when it belongs to the group, else the one
    /// last remembered there. figcraft's `group_cell` shown-tool rule.
    pub fn shown(&self, group: &Group, active: ToolId) -> ToolId {
        if group.tools.contains(&active) {
            active
        } else {
            self.remembered(group)
        }
    }
}

// ---------------------------------------------------------------------------
// The host
// ---------------------------------------------------------------------------

/// What the toolbar reads and does. The shell implements it over its own state; a test implements
/// it over a struct. Every mutation goes out through a method, never through a document handle,
/// so the toolbar can't grow a second mutation system.
pub trait ToolbarHost {
    /// The file kind and mode the groups come from.
    fn context(&self) -> ToolbarContext;
    /// The tool the engine is on now.
    fn active_tool(&self) -> ToolId;
    /// Run `tool.set` for `tool` (leaving Developer Mode first when the tool edits).
    fn set_tool(&mut self, tool: ToolId);

    /// The right panel's tab, for the mode switcher. Defaults to Design.
    fn mode(&self) -> Mode {
        Mode::Design
    }
    /// Switch the right panel / motion timeline. The toolbar doesn't own that state.
    fn set_mode(&mut self, _mode: Mode) {}

    /// Whether the Actions palette is open.
    fn actions_open(&self) -> bool {
        false
    }
    /// Toggle the Actions palette.
    fn toggle_actions(&mut self) {}

    /// Ask for another frame after a state change the toolbar itself can't repaint.
    fn request_repaint(&mut self) {}

    /// Place a board item the templates picker chose. The toolbar doesn't own the
    /// engine; the shell runs the choice's command.
    fn pick_board_item(&mut self, _choice: BoardChoice) {}
}

/// The mode switcher's five modes: Draw · Design · Prototype · Animation · Inspect (code).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Draw,
    #[default]
    Design,
    Prototype,
    Animation,
    Inspect,
}

impl Mode {
    pub const ALL: [Mode; 5] = [
        Mode::Draw,
        Mode::Design,
        Mode::Prototype,
        Mode::Animation,
        Mode::Inspect,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Mode::Draw => "Draw",
            Mode::Design => "Design",
            Mode::Prototype => "Prototype",
            Mode::Animation => "Animation",
            Mode::Inspect => "Inspect",
        }
    }
}

// ---------------------------------------------------------------------------
// Marks
// ---------------------------------------------------------------------------

/// The mark on a toolbar button, on figcraft's 16×16 grid with the origin top-left.
///
/// figcraft's `icons.rs` paints these from primitives. Here they are carried over as path data,
/// the same way the Layers panel carries its icons: GPUI's `svg()` hands the bytes to the window,
/// which renders them to an alpha mask and tints that with the element's text colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolMark {
    Blank,
    Move,
    Hand,
    Scale,
    Frame,
    Section,
    Slice,
    Rectangle,
    Line,
    Arrow,
    Ellipse,
    Polygon,
    Star,
    Pen,
    Pencil,
    ShapeBuilder,
    Text,
    TextOnPath,
    Comment,
    Annotation,
    Eyedropper,
    Sticky,
    Shapes,
    Connector,
    Marker,
    Highlighter,
    Eraser,
    Lasso,
    Stamp,
    MindMap,
    Code,
    Tape,
    Page,
    Chevron,
    Check,
    Actions,
    Prototype,
    Timer,
    Panels,
}

impl ToolMark {
    /// The mark for an engine tool. Every `ToolId` maps to one, so a new tool fails to compile
    /// here rather than drawing nothing.
    pub const fn of(tool: ToolId) -> ToolMark {
        match tool {
            ToolId::Move => ToolMark::Move,
            ToolId::Scale => ToolMark::Scale,
            ToolId::Hand => ToolMark::Hand,
            ToolId::Frame => ToolMark::Frame,
            ToolId::Section => ToolMark::Section,
            ToolId::Slice => ToolMark::Slice,
            ToolId::Rectangle => ToolMark::Rectangle,
            ToolId::Line => ToolMark::Line,
            ToolId::Arrow => ToolMark::Arrow,
            ToolId::Ellipse => ToolMark::Ellipse,
            ToolId::Polygon => ToolMark::Polygon,
            ToolId::Star => ToolMark::Star,
            ToolId::Pen => ToolMark::Pen,
            ToolId::Pencil => ToolMark::Pencil,
            ToolId::Text => ToolMark::Text,
            ToolId::TextOnPath => ToolMark::TextOnPath,
            ToolId::Comment => ToolMark::Comment,
            ToolId::Annotation => ToolMark::Annotation,
            ToolId::Eyedropper => ToolMark::Eyedropper,
            ToolId::ShapeBuilder => ToolMark::ShapeBuilder,
            ToolId::Sticky => ToolMark::Sticky,
            ToolId::BoardShape => ToolMark::Shapes,
            ToolId::Connector => ToolMark::Connector,
            ToolId::Marker => ToolMark::Marker,
            ToolId::Highlighter => ToolMark::Highlighter,
            ToolId::Eraser => ToolMark::Eraser,
            ToolId::Stamp => ToolMark::Stamp,
            ToolId::MindMap => ToolMark::MindMap,
            ToolId::CodeBlock => ToolMark::Code,
            ToolId::InkLasso => ToolMark::Lasso,
            ToolId::Tape => ToolMark::Tape,
            ToolId::Document => ToolMark::Page,
        }
    }

    /// The SVG body of the mark, on the 16×16 grid. Paint is `#000` throughout because GPUI's
    /// SVG path keeps only the alpha and tints with the element's text colour.
    pub fn body(self) -> &'static str {
        match self {
            ToolMark::Blank => "",
            ToolMark::Move => {
                "<path d=\"M8 2v12M2 8h12M8 2 6 4M8 2l2 2M8 14l-2-2M8 14l2-2M2 8l2-2M2 8l2 2M14 8l-2-2M14 8l-2 2\" stroke=\"#000\" stroke-width=\"1.2\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Hand => {
                "<path d=\"M5 8V4.5a1 1 0 0 1 2 0V8M7 8V3.5a1 1 0 0 1 2 0V8M9 8V4.5a1 1 0 0 1 2 0V9M5 8V6.5a1 1 0 0 0-2 0V10c0 2 1.5 3.5 3.5 3.5h1.5c2 0 3.5-1.5 3.5-3.5V9\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
            }
            ToolMark::Scale => {
                "<path d=\"M3 13 13 3M3 13v-4M3 13h4M13 3v4M13 3h-4\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Frame => {
                "<path d=\"M5.5 2v12M10.5 2v12M2 5.5h12M2 10.5h12\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Section => {
                "<rect x=\"2.5\" y=\"5.5\" width=\"11\" height=\"8\" rx=\"1\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/><rect x=\"2\" y=\"2\" width=\"7\" height=\"4\" rx=\"1\" fill=\"#000\"/>"
            }
            ToolMark::Slice => {
                "<rect x=\"2.5\" y=\"2.5\" width=\"11\" height=\"11\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-dasharray=\"2.4 2\"/><path d=\"M2.5 13.5 13.5 2.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Rectangle => {
                "<rect x=\"2.5\" y=\"2.5\" width=\"11\" height=\"11\" rx=\"1\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/>"
            }
            ToolMark::Line => {
                "<path d=\"M2.5 13.5 13.5 2.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Arrow => {
                "<path d=\"M2.5 13.5 13 3\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/><path d=\"M7.5 2.5H13.5V8.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
            }
            ToolMark::Ellipse => {
                "<circle cx=\"8\" cy=\"8\" r=\"5.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/>"
            }
            ToolMark::Polygon => "<polygon points=\"8,2.5 13.5,12.5 2.5,12.5\" fill=\"#000\"/>",
            ToolMark::Star => {
                "<polygon points=\"8,2.6 9.59,6.42 13.71,6.75 10.57,9.43 11.53,13.45 8,11.3 4.47,13.45 5.43,9.43 2.29,6.75 6.41,6.42\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\"/>"
            }
            ToolMark::Pen => {
                "<path d=\"M8 2 11.5 9 8 13 4.5 9Z\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\"/><path d=\"M8 6v7\" stroke=\"#000\" stroke-width=\"1.1\"/><circle cx=\"8\" cy=\"10\" r=\"1\" fill=\"#000\"/>"
            }
            ToolMark::Pencil => {
                "<path d=\"M3 13l.5-2.5 7-7 2 2-7 7z\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\"/><path d=\"M10 4l2 2\" stroke=\"#000\" stroke-width=\"1.1\"/>"
            }
            ToolMark::ShapeBuilder => {
                "<circle cx=\"6\" cy=\"6\" r=\"3.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/><circle cx=\"10\" cy=\"10\" r=\"3.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/>"
            }
            ToolMark::Text => {
                "<path d=\"M2 3.5H13M7.5 3V13M2.5 3V6M12.5 3V6M5 12.5H10\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            ToolMark::TextOnPath => {
                "<path d=\"M2 11c2-4 10-4 12 0\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/><path d=\"M6 3h5M8.5 3v6\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Comment => {
                "<path d=\"M2.5 3.5h11v7h-6l-3 2.5v-2.5h-2z\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\"/>"
            }
            ToolMark::Annotation => {
                "<path d=\"M2.5 3.5h11v7h-6l-3 2.5v-2.5h-2z\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\"/><circle cx=\"11\" cy=\"6\" r=\"1.2\" fill=\"#000\"/>"
            }
            ToolMark::Eyedropper => {
                "<path d=\"M3 13l6-6M9 3l4 4M11 2l3 3-2 2-3-3z\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Sticky => {
                "<path d=\"M3 3h10v7l-3 3H3z\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\"/><path d=\"M10 13v-3h3\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/>"
            }
            ToolMark::Shapes => {
                "<rect x=\"2.5\" y=\"2.5\" width=\"6\" height=\"6\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/><circle cx=\"10.5\" cy=\"10.5\" r=\"3\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/>"
            }
            ToolMark::Connector => {
                "<circle cx=\"3\" cy=\"13\" r=\"1.4\" fill=\"#000\"/><circle cx=\"13\" cy=\"3\" r=\"1.4\" fill=\"#000\"/><path d=\"M3 12V8a2 2 0 0 1 2-2h6\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/>"
            }
            ToolMark::Marker => {
                "<path d=\"M4 12l1-3 6-6 2 2-6 6z\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\"/><path d=\"M3 13h3\" stroke=\"#000\" stroke-width=\"1.4\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Highlighter => {
                "<path d=\"M4 11l2-2 6-6 2 2-6 6z\" fill=\"#000\"/><path d=\"M3 13h6\" stroke=\"#000\" stroke-width=\"2.4\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Eraser => {
                "<path d=\"M5 13l-2-2 6-6 2 2-6 6z\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\"/><path d=\"M9 13h4\" stroke=\"#000\" stroke-width=\"1.1\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Lasso => {
                "<ellipse cx=\"8\" cy=\"7\" rx=\"5.5\" ry=\"4\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-dasharray=\"2.2 1.8\"/><path d=\"M6 10.5c-1 1 0 2.5 2 2.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Stamp => {
                "<path d=\"M6 3h4v4l2 3H4l2-3z\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\"/><path d=\"M3 12h10\" stroke=\"#000\" stroke-width=\"2\" stroke-linecap=\"round\"/>"
            }
            ToolMark::MindMap => {
                "<rect x=\"6\" y=\"6\" width=\"4\" height=\"4\" rx=\"1\" fill=\"#000\"/><circle cx=\"3\" cy=\"3\" r=\"1.5\" fill=\"#000\"/><circle cx=\"13\" cy=\"3\" r=\"1.5\" fill=\"#000\"/><circle cx=\"3\" cy=\"13\" r=\"1.5\" fill=\"#000\"/><circle cx=\"13\" cy=\"13\" r=\"1.5\" fill=\"#000\"/><path d=\"M7 7 4 4M9 7l3-3M7 9l-3 3M9 9l3 3\" stroke=\"#000\" stroke-width=\"1.1\"/>"
            }
            ToolMark::Code => {
                "<path d=\"M6 5 3 8l3 3M10 5l3 3-3 3\" stroke=\"#000\" stroke-width=\"1.2\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
            }
            ToolMark::Tape => {
                "<circle cx=\"8\" cy=\"8\" r=\"5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/><circle cx=\"8\" cy=\"8\" r=\"1.8\" fill=\"#000\"/><path d=\"M8 13v2h3\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Page => {
                "<polygon points=\"3.5,2.5 9.5,2.5 12.5,5.5 12.5,13.5 3.5,13.5\" fill=\"#000\"/><path d=\"M9.5 2.5V5.5H12.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Chevron => {
                "<path d=\"M4.5 6 8 9.5 11.5 6\" stroke=\"#000\" stroke-width=\"1.2\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
            }
            ToolMark::Check => {
                "<path d=\"M3.5 8.5 6.5 11.5 12.5 4.5\" stroke=\"#000\" stroke-width=\"1.3\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>"
            }
            ToolMark::Actions => "<path d=\"M9 2 4 9h3l-1 5 5-7H8z\" fill=\"#000\"/>",
            ToolMark::Prototype => "<path d=\"M5 3l7 5-7 5z\" fill=\"#000\"/>",
            ToolMark::Timer => {
                "<circle cx=\"8\" cy=\"9\" r=\"4.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/><path d=\"M8 9V6M6 2h4\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            ToolMark::Panels => {
                "<rect x=\"2.5\" y=\"3.5\" width=\"11\" height=\"9\" rx=\"1\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/><path d=\"M5.5 4V12M10.5 4V12\" stroke=\"#000\" stroke-width=\"1.1\"/>"
            }
        }
    }

    /// The ported figcraft icon this mark stands for, the one the reference's toolbar paints.
    /// `None` only for Blank (and a mark the icon set lacks), which falls back to `svg`.
    pub fn icon(self) -> Option<crate::engine::icons::Icon> {
        use crate::engine::icons::Icon;
        Some(match self {
            ToolMark::Blank => return None,
            ToolMark::Move => Icon::Move,
            ToolMark::Hand => Icon::Hand,
            ToolMark::Scale => Icon::Scale,
            ToolMark::Frame => Icon::Frame,
            ToolMark::Section => Icon::Section,
            ToolMark::Slice => Icon::Slice,
            ToolMark::Rectangle => Icon::Rectangle,
            ToolMark::Line => Icon::Line,
            ToolMark::Arrow => Icon::Arrow,
            ToolMark::Ellipse => Icon::Ellipse,
            ToolMark::Polygon => Icon::Polygon,
            ToolMark::Star => Icon::Star,
            ToolMark::Pen => Icon::Pen,
            ToolMark::Pencil => Icon::Pencil,
            ToolMark::ShapeBuilder => Icon::ShapeBuilder,
            ToolMark::Text => Icon::Text,
            ToolMark::TextOnPath => Icon::TextOnPath,
            ToolMark::Comment => Icon::Comment,
            ToolMark::Annotation => Icon::Annotate,
            ToolMark::Eyedropper => Icon::Eyedropper,
            // toolbar.rs: (ToolId::Sticky, Icon::Board).
            ToolMark::Sticky => Icon::Board,
            ToolMark::Shapes => Icon::Shapes,
            ToolMark::Connector => Icon::Connector,
            ToolMark::Marker => Icon::Marker,
            ToolMark::Highlighter => Icon::Highlighter,
            ToolMark::Eraser => Icon::Eraser,
            ToolMark::Lasso => Icon::Lasso,
            ToolMark::Stamp => Icon::Stamp,
            ToolMark::MindMap => Icon::MindMap,
            ToolMark::Code => Icon::Code,
            ToolMark::Tape => Icon::Tape,
            ToolMark::Page => Icon::Page,
            ToolMark::Chevron => Icon::Chevron,
            ToolMark::Check => Icon::Check,
            ToolMark::Actions => Icon::Actions,
            ToolMark::Prototype => Icon::Prototype,
            ToolMark::Panels => Icon::Panels,
            ToolMark::Timer => Icon::Timer,
        })
    }

    /// The mark as a standalone SVG document on a 16×16 viewBox.
    pub fn svg(self) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\" width=\"16\" height=\"16\">{}</svg>",
            self.body()
        )
    }
}

/// The mode switcher's mark for `mode`.
pub fn mode_mark(mode: Mode) -> ToolMark {
    match mode {
        Mode::Draw => ToolMark::Pencil,
        Mode::Design => ToolMark::Frame,
        Mode::Prototype => ToolMark::Prototype,
        Mode::Animation => ToolMark::Timer,
        Mode::Inspect => ToolMark::Code,
    }
}

// ---------------------------------------------------------------------------
// The view
// ---------------------------------------------------------------------------

/// The toolbar view: the pill, its groups, their flyouts and the mode switcher.
///
/// It owns no document state. The active tool and the file kind are read from the
/// [`ToolbarHost`] every frame, and every choice goes back to it through [`ToolbarHost::set_tool`]
/// and friends. What it does own is the toolbar's own state: the open flyout, the hovered button,
/// and the tool each group last showed ([`ToolbarState`]).
pub struct Toolbar {
    host: Box<dyn ToolbarHost>,
    state: ToolbarState,
    /// The templates picker's open menu, filter and marked card.
    board_picker: Rc<RefCell<BoardPickerState>>,
}

impl Toolbar {
    pub fn new(host: Box<dyn ToolbarHost>) -> Self {
        Toolbar {
            host,
            state: ToolbarState::default(),
            board_picker: Rc::new(RefCell::new(BoardPickerState::new())),
        }
    }

    pub fn state(&self) -> &ToolbarState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut ToolbarState {
        &mut self.state
    }

    pub fn host(&self) -> &dyn ToolbarHost {
        self.host.as_ref()
    }

    /// An icon element, rendered from the SVG bytes of `mark`.
    fn mark(mark: ToolMark, size_px: f32, color: u32) -> Svg {
        // The ported icon set's drawing, so the toolbar paints figcraft's glyphs.
        let data = match mark.icon() {
            Some(icon) => icon.svg_document(),
            None => mark.svg(),
        };
        svg()
            .data(data.as_bytes())
            .w(px(size_px))
            .h(px(size_px))
            .text_color(rgb(color))
            .flex_shrink_0()
    }

    /// A square tool button: accent when active, tinted on hover, dimmed when the tool doesn't
    /// belong to this file kind. figcraft's `tool_cell`.
    fn tool_button(
        &self,
        tool: ToolId,
        active: bool,
        context: ToolbarContext,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let enabled = tool_enabled(tool, context);
        // The reference's `tool_cell`: the chosen tool filled with the accent.
        let icon = if active {
            theme::tokens_now().accent_on
        } else {
            theme::tokens_now().icon
        };
        let selector = format!("toolbar-tool-{}", tool.id());
        let mut button = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .justify_center()
            .w(px(TOOL_CELL))
            .h(px(TOOL_CELL))
            .rounded(px(5.0))
            .child(Self::mark(ToolMark::of(tool), GLYPH, icon));
        if enabled {
            button = button
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                    this.host.set_tool(tool);
                    this.state.close_group();
                    cx.notify();
                }));
        } else {
            // A tool the current file kind doesn't offer is shown dimmed and is
            // not clickable: running it would set a tool that cannot act here.
            button = button.opacity(0.4);
        }
        if active {
            button = button.bg(rgb(theme::tokens_now().accent));
        }
        button
    }

    /// A drawing tool in Draw mode: the tool itself standing in the pill, taller and in the
    /// accent when chosen. figcraft's `standing_cell`, without its pencil-lead ink colour (the
    /// ink bar owns that).
    fn standing_button(
        &self,
        tool: ToolId,
        active: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rise = if active { -12.0 } else { -4.0 };
        let body_h = if active { 30.0 } else { 22.0 };
        div()
            .id(SharedString::from(format!("toolbar-stand-{}", tool.id())))
            .flex()
            .items_center()
            .justify_center()
            .w(px(TOOL_CELL))
            .h(px(TOOL_CELL))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                this.host.set_tool(tool);
                this.state.close_group();
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .mt(px(rise))
                    .w(px(12.0))
                    .h(px(body_h))
                    .rounded_sm()
                    .bg(rgb(if active {
                        theme::tokens_now().selected_row
                    } else {
                        theme::tokens_now().field
                    }))
                    .border_1()
                    .border_color(rgb(if active {
                        theme::tokens_now().accent
                    } else {
                        theme::tokens_now().border
                    }))
                    .child(Self::mark(
                        ToolMark::of(tool),
                        10.0,
                        if active {
                            theme::tokens_now().accent
                        } else {
                            theme::tokens_now().text_secondary
                        },
                    )),
            )
    }

    /// The caret after a group's button: opens or closes its flyout.
    fn flyout_caret(
        &self,
        group: &'static Group,
        open: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut caret = div()
            .id(SharedString::from(format!("toolbar-caret-{}", group.key)))
            .flex()
            .items_center()
            .justify_center()
            .w(px(FLYOUT_W))
            .h(px(TOOL_CELL))
            .rounded_sm()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                this.state.toggle_group(group.key);
                cx.notify();
            }))
            .child(Self::mark(
                ToolMark::Chevron,
                CARET,
                theme::tokens_now().text_tertiary,
            ));
        if open {
            caret = caret.bg(rgb(theme::tokens_now().hover));
        }
        caret
    }

    /// One flyout item: check, mark, name, shortcut. figcraft's `flyout` row.
    fn flyout_item(
        &self,
        group: &'static Group,
        tool: ToolId,
        checked: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shortcut = tool.shortcut();
        let hint = if shortcut.is_empty() {
            String::new()
        } else {
            pretty_shortcut(shortcut)
        };
        div()
            .id(SharedString::from(format!(
                "toolbar-flyout-{}-{}",
                group.key,
                tool.id()
            )))
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(MENU_ITEM_H))
            .px(px(8.0))
            .rounded_sm()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                this.state.remember(group, tool);
                this.host.set_tool(tool);
                this.state.close_group();
                cx.notify();
            }))
            .child(Self::mark(
                if checked {
                    ToolMark::Check
                } else {
                    ToolMark::Blank
                },
                12.0,
                theme::tokens_now().accent,
            ))
            .child(Self::mark(
                ToolMark::of(tool),
                16.0,
                theme::tokens_now().text_secondary,
            ))
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.0))
                    .text_color(rgb(theme::tokens_now().text))
                    .child(tool.label()),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(hint),
            )
    }

    /// A group's flyout above its button.
    fn flyout(&self, group: &'static Group, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.host.active_tool();
        let mut menu = div()
            .absolute()
            .left(px(0.0))
            .bottom(px(TOOL_CELL + 8.0))
            .flex()
            .flex_col()
            .w(px(MENU_W))
            .p(px(8.0))
            .bg(rgb(theme::tokens_now().field))
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
            .rounded_lg();
        for &tool in group.tools {
            menu = menu.child(self.flyout_item(group, tool, tool == active, cx));
        }
        if group.options != Options::None {
            menu = menu.child(
                div()
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child("Board options are not ported yet"),
            );
        }
        menu
    }

    /// One group: its shown tool, its caret, and its flyout while open. figcraft's `group_cell`.
    fn group_cell(
        &self,
        group: &'static Group,
        active: ToolId,
        context: ToolbarContext,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let shown = self.state.shown(group, active);
        let in_group = group.tools.contains(&active);
        let open = self.state.is_open(group.key);
        let mut cell = div().relative().flex().items_center().gap(px(FLYOUT_GAP));
        if group.stand {
            cell = cell.child(self.standing_button(shown, in_group, cx));
        } else {
            cell = cell.child(self.tool_button(shown, in_group, context, cx));
        }
        if group.has_flyout() {
            cell = cell.child(self.flyout_caret(group, open, cx));
        }
        if open {
            cell = cell.child(self.flyout(group, cx));
        }
        cell
    }

    /// The Actions palette's button: it reads on while the palette is open.
    fn actions_button(&self, open: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let mut button = div()
            .id("toolbar-actions")
            // GPUI's hook for locating an element from a test; a no-op in release builds.
            .debug_selector(|| "toolbar-actions".to_owned())
            .flex()
            .items_center()
            .justify_center()
            .w(px(TOOL_CELL))
            .h(px(TOOL_CELL))
            .rounded_md()
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                this.host.toggle_actions();
                cx.notify();
            }))
            .child(Self::mark(
                ToolMark::Actions,
                GLYPH,
                if open {
                    theme::tokens_now().accent
                } else {
                    theme::tokens_now().text_secondary
                },
            ));
        if open {
            button = button.bg(rgb(theme::tokens_now().selected_row));
        }
        button
    }

    /// figcraft's `mode_switcher`: a `field` segment; the current mode lifts with a plain
    /// `panel` inset (2px in, radius 3), the others hover-fill the whole cell.
    fn mode_switcher(&self, active: Mode, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::tokens_now();
        let mut switcher = div()
            .flex()
            .items_center()
            .h(px(TOOL_CELL))
            .rounded(px(5.0))
            .bg(rgb(t.field));
        for mode in Mode::ALL {
            let on = mode == active;
            let mark = Self::mark(
                mode_mark(mode),
                MODE_GLYPH,
                if on { t.accent_text } else { t.icon_secondary },
            );
            let mut segment = div()
                .id(SharedString::from(format!("toolbar-mode-{}", mode.label())))
                .flex()
                .items_center()
                .justify_center()
                .w(px(TOOL_CELL))
                .h(px(TOOL_CELL))
                .rounded(px(5.0))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                    this.host.set_mode(mode);
                    cx.notify();
                }));
            segment = if on {
                segment.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(TOOL_CELL - 4.0))
                        .rounded(px(3.0))
                        .bg(rgb(t.panel))
                        .child(mark),
                )
            } else {
                segment
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .child(mark)
            };
            switcher = switcher.child(segment);
        }
        switcher
    }
}

impl Render for Toolbar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let context = self.host.context();
        let active = self.host.active_tool();
        let mode = self.host.mode();
        let actions_open = self.host.actions_open();
        let groups = groups_for(context);

        let mut pill = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(GAP))
            .px(px(PAD))
            .h(px(PILL_H))
            .bg(rgb(theme::tokens_now().panel))
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
            .rounded_lg();
        for group in groups {
            pill = pill.child(self.group_cell(group, active, context, cx));
        }
        pill = pill.child(div().w(px(DIVIDER)));
        pill = pill.child(self.actions_button(actions_open, cx));
        pill = pill.child(self.mode_switcher(mode, cx));
        // The templates picker is a board's (the reference draws it on boards only).
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_1()
            .child(pill)
            .when(context.board, |column| {
                column.child(widget_board_picker::picker(
                    Rc::clone(&self.board_picker),
                    cx,
                ))
            })
    }
}

impl BoardPickerHost for Toolbar {
    /// A card was chosen: the picker closed itself, the shell places the board item.
    fn pick_board_item(&mut self, choice: BoardChoice, cx: &mut Context<Self>) {
        self.host.pick_board_item(choice);
        self.host.request_repaint();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::{point, size, Entity, Modifiers, TestAppContext, VisualTestContext};

    fn keys(groups: &[Group]) -> Vec<&'static str> {
        groups.iter().map(|g| g.key).collect()
    }

    #[test]
    fn group_order_is_figcrafts() {
        assert_eq!(
            keys(GROUPS),
            ["move", "frame", "shape", "pen", "text", "comment"]
        );
        // Developer Mode is the design file's toolbar plus Annotation at the end.
        assert_eq!(
            keys(DEV_GROUPS),
            [
                "move",
                "frame",
                "shape",
                "pen",
                "text",
                "comment",
                "annotation"
            ]
        );
        // Draw mode puts Pen and Pencil standing right after Move.
        assert_eq!(
            keys(DRAW_GROUPS),
            [
                "move",
                "draw_pen",
                "draw_pencil",
                "frame",
                "shape",
                "text",
                "comment"
            ]
        );
        assert_eq!(
            keys(BOARD_GROUPS),
            [
                "bmove",
                "ink",
                "sticky",
                "bshape",
                "connector",
                "btext",
                "section",
                "stamp",
                "tape",
                "comment"
            ]
        );
        // The same group appears in several toolbars, and every key in one toolbar is unique.
        for groups in [GROUPS, DEV_GROUPS, DRAW_GROUPS, BOARD_GROUPS] {
            let mut seen = keys(groups);
            seen.sort_unstable();
            seen.dedup();
            assert_eq!(seen.len(), groups.len(), "duplicate group key");
        }
    }

    #[test]
    fn the_active_tool_is_shown_in_its_group() {
        let mut state = ToolbarState::default();
        // The active tool wins when it belongs to the group.
        assert_eq!(state.shown(&MOVE, ToolId::Hand), ToolId::Hand);
        // Otherwise the group shows its first tool...
        assert_eq!(state.shown(&MOVE, ToolId::Rectangle), ToolId::Move);
        // ...or the one last picked from its flyout.
        state.remember(&MOVE, ToolId::Scale);
        assert_eq!(state.shown(&MOVE, ToolId::Rectangle), ToolId::Scale);
        // The active tool still wins over the remembered one.
        assert_eq!(state.shown(&MOVE, ToolId::Hand), ToolId::Hand);
        // A tool the group doesn't have is not remembered.
        state.remember(&MOVE, ToolId::Star);
        assert_eq!(state.remembered(&MOVE), ToolId::Scale);
    }

    #[test]
    fn one_command_per_button() {
        for groups in [GROUPS, DEV_GROUPS, DRAW_GROUPS, BOARD_GROUPS] {
            let mut seen = Vec::new();
            for group in groups {
                for &tool in group.tools {
                    let (id, params) = tool_command(tool);
                    assert_eq!(id, "tool.set");
                    assert_eq!(params, json!({ "tool": tool.id() }));
                    // Each tool is one button in one group: a toolbar never draws it twice.
                    assert!(!seen.contains(&tool), "{tool:?} drawn twice in one toolbar");
                    seen.push(tool);
                }
            }
        }
    }

    #[test]
    fn board_tools_are_disabled_in_a_design_file() {
        // A board tool has no place in a design file...
        assert!(!tool_enabled(ToolId::Marker, ToolbarContext::DESIGN));
        assert!(!tool_enabled(ToolId::Sticky, ToolbarContext::DESIGN));
        // ...and a design tool none on a board.
        assert!(!tool_enabled(ToolId::Rectangle, ToolbarContext::BOARD));
        assert!(!tool_enabled(ToolId::Frame, ToolbarContext::BOARD));
        // Each is enabled where its toolbar offers it.
        assert!(tool_enabled(ToolId::Marker, ToolbarContext::BOARD));
        assert!(tool_enabled(ToolId::Rectangle, ToolbarContext::DESIGN));
        // Tools both toolbars have stay enabled on both.
        for tool in [ToolId::Move, ToolId::Hand, ToolId::Text, ToolId::Section] {
            assert!(tool_enabled(tool, ToolbarContext::DESIGN), "{tool:?}");
            assert!(tool_enabled(tool, ToolbarContext::BOARD), "{tool:?}");
        }
        // Developer Mode is still a design file: it shows Annotation and keeps the design tools.
        let dev = ToolbarContext {
            dev_mode: true,
            ..ToolbarContext::DESIGN
        };
        assert_eq!(keys(groups_for(dev)), keys(DEV_GROUPS));
        assert!(tool_enabled(ToolId::Annotation, dev));
        assert!(tool_enabled(ToolId::Rectangle, dev));
        // Draw mode swaps the groups for the drawing toolbar.
        let draw = ToolbarContext {
            draw_mode: true,
            ..ToolbarContext::DESIGN
        };
        assert_eq!(keys(groups_for(draw)), keys(DRAW_GROUPS));
        assert!(tool_enabled(ToolId::Pencil, draw));
        assert_eq!(
            keys(groups_for(ToolbarContext::BOARD)),
            keys(BOARD_GROUPS),
            "a board shows the board groups"
        );
        assert_eq!(keys(groups_for(ToolbarContext::DESIGN)), keys(GROUPS));
    }

    #[test]
    fn flyouts_open_close_and_remember() {
        let mut state = ToolbarState::default();
        assert!(!state.is_open("pen"));
        state.toggle_group("pen");
        assert!(state.is_open("pen"));
        // Opening another closes the first: one flyout at a time.
        state.toggle_group("shape");
        assert!(!state.is_open("pen"));
        assert!(state.is_open("shape"));
        state.toggle_group("shape");
        assert!(!state.is_open("shape"));
        state.toggle_group("text");
        state.close_group();
        assert_eq!(state.open, None);
    }

    #[test]
    fn a_group_collapses_when_it_has_more_than_one_tool_or_options() {
        // One tool, no options: a plain button.
        assert!(!COMMENT.has_flyout());
        // More than one tool: a caret and a flyout.
        assert!(MOVE.has_flyout());
        assert!(PEN.has_flyout());
        // One tool with options still opens a flyout (a board's colours, shapes, stamps, tape).
        let sticky = BOARD_GROUPS
            .iter()
            .find(|g| g.key == "sticky")
            .expect("a board has its sticky tool");
        assert_eq!(sticky.tools.len(), 1);
        assert_eq!(sticky.options, Options::Colors);
        assert!(sticky.has_flyout());
    }

    #[test]
    fn the_toolbar_paints_the_reference_icons() {
        use crate::engine::icons::Icon;
        // toolbar.rs's tool table: Move draws Icon::Move (the cursor), Sticky Icon::Board.
        assert_eq!(ToolMark::of(ToolId::Move).icon(), Some(Icon::Move));
        assert_eq!(ToolMark::of(ToolId::Sticky).icon(), Some(Icon::Board));
        assert_eq!(
            ToolMark::of(ToolId::Annotation).icon(),
            Some(Icon::Annotate)
        );
        for tool in ToolId::ALL {
            assert!(
                ToolMark::of(tool).icon().is_some(),
                "{tool:?} has a ported icon"
            );
        }
    }

    #[test]
    fn every_engine_tool_has_a_mark() {
        for tool in ToolId::ALL {
            let mark = ToolMark::of(tool);
            assert_ne!(mark, ToolMark::Blank, "{tool:?} has no mark");
            assert!(!mark.body().is_empty(), "{tool:?} draws nothing");
            let svg = mark.svg();
            assert!(
                svg.starts_with("<svg") && svg.ends_with("</svg>"),
                "{tool:?}"
            );
        }
        // The marks the chrome draws are real too.
        for mark in [
            ToolMark::Chevron,
            ToolMark::Check,
            ToolMark::Actions,
            ToolMark::Prototype,
            ToolMark::Timer,
            ToolMark::Panels,
        ] {
            assert!(!mark.body().is_empty(), "{mark:?} draws nothing");
        }
    }

    #[test]
    fn the_mode_switcher_reads_draw_design_prototype_animation_inspect() {
        let labels: Vec<&str> = Mode::ALL.iter().map(|m| m.label()).collect();
        assert_eq!(
            labels,
            ["Draw", "Design", "Prototype", "Animation", "Inspect"]
        );
        assert_eq!(mode_mark(Mode::Draw), ToolMark::Pencil);
        assert_eq!(mode_mark(Mode::Inspect), ToolMark::Code);
    }

    #[test]
    fn a_tooltip_names_the_tool_and_its_shortcut() {
        let tip = tooltip(ToolId::Move);
        assert!(tip.starts_with("Move"), "{tip}");
        // The shortcut comes from the engine's keymap; when it has one it is appended.
        let shortcut = ToolId::Move.shortcut();
        if !shortcut.is_empty() {
            assert!(tip.ends_with(&pretty_shortcut(shortcut)), "{tip}");
        }
        assert_eq!(tooltip(ToolId::Hand).split("  ").next(), Some("Hand tool"));
    }

    /// A host over a plain struct, so the trait's contract is exercised without a window.
    struct TestHost {
        context: ToolbarContext,
        active: ToolId,
        chosen: Vec<ToolId>,
        mode: Mode,
        actions: bool,
    }

    impl ToolbarHost for TestHost {
        fn context(&self) -> ToolbarContext {
            self.context
        }

        fn active_tool(&self) -> ToolId {
            self.active
        }

        fn set_tool(&mut self, tool: ToolId) {
            self.active = tool;
            self.chosen.push(tool);
        }

        fn mode(&self) -> Mode {
            self.mode
        }

        fn set_mode(&mut self, mode: Mode) {
            self.mode = mode;
        }

        fn actions_open(&self) -> bool {
            self.actions
        }

        fn toggle_actions(&mut self) {
            self.actions = !self.actions;
        }
    }

    #[test]
    fn the_host_round_trips_a_choice() {
        let mut host = TestHost {
            context: ToolbarContext::DESIGN,
            active: ToolId::Move,
            chosen: Vec::new(),
            mode: Mode::Design,
            actions: false,
        };
        let (_, params) = tool_command(ToolId::Pen);
        let tool =
            ToolId::from_id(params["tool"].as_str().expect("a tool id")).expect("a known tool");
        host.set_tool(tool);
        assert_eq!(host.active_tool(), ToolId::Pen);
        assert_eq!(host.chosen, [ToolId::Pen]);
        host.set_mode(Mode::Inspect);
        assert_eq!(host.mode(), Mode::Inspect);
        host.toggle_actions();
        assert!(host.actions_open());
    }

    /// Draw the toolbar in its window and settle.
    fn draw(window: &mut VisualTestContext, view: &Entity<Toolbar>) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// A design file has no templates picker under the pill, as in the reference.
    #[gpui::test]
    fn a_design_file_has_no_templates_picker(cx: &mut TestAppContext) {
        let host = TestHost {
            context: ToolbarContext::DESIGN,
            active: ToolId::Move,
            chosen: Vec::new(),
            mode: Mode::Design,
            actions: false,
        };
        let (view, window) =
            crate::engine::ui::test_window(cx, |_, _| Toolbar::new(Box::new(host)));
        draw(window, &view);
        assert!(window.debug_bounds("board-picker-trigger").is_none());
    }

    #[gpui::test]
    fn the_toolbar_mounts_the_templates_picker(cx: &mut TestAppContext) {
        let host = TestHost {
            context: ToolbarContext {
                board: true,
                ..ToolbarContext::DESIGN
            },
            active: ToolId::Move,
            chosen: Vec::new(),
            mode: Mode::Design,
            actions: false,
        };
        let (view, window) =
            crate::engine::ui::test_window(cx, |_, _| Toolbar::new(Box::new(host)));
        draw(window, &view);
        assert!(
            window.debug_bounds("board-picker").is_none(),
            "the templates menu starts closed"
        );
        assert!(
            window.debug_bounds("board-choice-0").is_none(),
            "no cards before it opens"
        );
        let trigger = window
            .debug_bounds("board-picker-trigger")
            .expect("the templates button is in the toolbar");
        window.simulate_click(trigger.center(), Modifiers::none());
        window.run_until_parked();
        draw(window, &view);
        assert!(
            window.debug_bounds("board-picker").is_some(),
            "the templates menu opened"
        );
        let card = window
            .debug_bounds("board-choice-0")
            .expect("the first template card");
        assert!(
            card.size.width > px(0.0) && card.size.height > px(0.0),
            "the card grid is laid out: {card:?}"
        );
        window.simulate_click(card.center(), Modifiers::none());
        window.run_until_parked();
        draw(window, &view);
        assert!(
            window.debug_bounds("board-picker").is_none(),
            "choosing a card closes the menu"
        );
    }
}
