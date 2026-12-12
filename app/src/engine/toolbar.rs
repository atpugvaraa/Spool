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

use std::collections::HashMap;

use figcraft_engine::ToolId;
use figcraft_engine::keymap::{Platform, display};
use serde_json::{Value, json};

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
    pub const fn standing(key: &'static str, name: &'static str, tools: &'static [ToolId]) -> Group {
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

    /// The tool shown on the group's button: `active` when it belongs to this group, else the
    /// first tool.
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
    Group::with_options("tape", "Washi tape patterns", &[ToolId::Tape], Options::Tapes),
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

/// The toolbar's own state: what is hovered, which flyout is open, and which tool each group last
/// showed. figcraft keeps the last one in egui temp data; it is a field here, because the toolbar
/// is a view rather than a stateless `show_*` function.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolbarState {
    pub hover: Option<ToolId>,
    pub open: Option<&'static str>,
    remembered: HashMap<&'static str, ToolId>,
}

impl ToolbarState {
    /// The pointer entered (or left) a tool button.
    pub fn hover_tool(&mut self, tool: Option<ToolId>) {
        self.hover = tool;
    }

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

    pub fn is_open(&self, key: &'static str) -> bool {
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
