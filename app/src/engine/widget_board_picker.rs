//! The board picker widget: figcraft's templates picker, ported to GPUI.
//!
//! # What this module owns
//!
//! figcraft's `crates/ui-egui/src/widgets/board_picker.rs` is the
//! specification: a toolbar button that opens a popover of the board
//! templates, each a card with a picture of itself, plus one card for an
//! empty table; choosing a card runs the engine's own command
//! (`board.template` with the template's id, or `board.table`).
//!
//! This module owns the same picker as one self-contained GPUI widget:
//!
//! 1. **The model.** [`BoardChoice`] is one card: one of the engine's
//!    [`TEMPLATES`] or the table, with its label, its mark and the engine
//!    command it runs. The choices come from the engine, never from a list
//!    kept here.
//! 2. **The state.** [`BoardPickerState`] is the open menu, the filter text
//!    and which choice is marked. Presentation only: never in the document.
//! 3. **The host.** [`BoardPickerHost`] is the surface that runs a chosen
//!    item's command: the widget asks, the surface that owns the engine runs
//!    it.
//! 4. **The drawing.** [`picker`] draws the trigger and, while it is open,
//!    the popup grid of cards.
//!
//! # The marks, not the pictures
//!
//! figcraft draws each template as a small render of the template itself.
//! Spool has no thumbnail pipeline for a widget to call, so every template
//! card carries the templates mark and the table card the table mark -- the
//! same marks figcraft itself falls back to when a picture cannot be drawn.
//! The marks are transcribed from figcraft's `icons/draw.rs`.
//!
//! # What is added over the reference
//!
//! figcraft's picker has no search and no marked item: it is a fixed grid of
//! six cards. This port keeps a filter and a keyboard-marked choice, because
//! the widget is drawn in Spool's inspector-style flow rather than as a
//! canvas popover, and a list that takes keys has to say which item Enter
//! would take. The filter narrows the cards by label; the marked card is the
//! one a click or Enter picks.

use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;

use figcraft_engine::board_templates::{BoardTemplate, TEMPLATES};
use gpui::{
    div, px, rgb, svg, AnyElement, Context, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled,
};
use serde_json::{json, Value as JsonValue};

use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// One card of the board picker.
///
/// The engine's templates are the authority: a choice holds the engine's own
/// [`BoardTemplate`], so its label and its command are read from the engine
/// rather than copied here.
#[derive(Clone, Copy)]
pub enum BoardChoice {
    /// One of the engine's board templates.
    Template(&'static BoardTemplate),
    /// An empty table.
    Table,
}

impl BoardChoice {
    /// Every choice, in the order figcraft draws them: the templates, then
    /// the table.
    pub fn all() -> Vec<BoardChoice> {
        TEMPLATES
            .iter()
            .map(BoardChoice::Template)
            .chain(std::iter::once(BoardChoice::Table))
            .collect()
    }

    /// The label the card shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::Template(template) => template.name,
            Self::Table => "Table",
        }
    }

    /// One line about what the choice makes.
    pub fn description(self) -> &'static str {
        match self {
            Self::Template(template) => template.description,
            Self::Table => "An empty table",
        }
    }

    /// The mark the card draws.
    ///
    /// figcraft draws the template's picture; without a thumbnail pipeline
    /// every template falls back to the templates mark, the way figcraft's
    /// own picker does when a picture cannot be drawn.
    pub fn mark(self) -> BoardMark {
        match self {
            Self::Template(_) => BoardMark::Templates,
            Self::Table => BoardMark::Table,
        }
    }

    /// The engine command this choice runs, and its params.
    ///
    /// figcraft's own pair: `board.template` with `{"name": <id>}`, or
    /// `board.table` with no params.
    pub fn command(self) -> (&'static str, JsonValue) {
        match self {
            Self::Template(template) => ("board.template", json!({ "name": template.id })),
            Self::Table => ("board.table", json!({})),
        }
    }
}

impl PartialEq for BoardChoice {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Template(a), Self::Template(b)) => a.id == b.id,
            (Self::Table, Self::Table) => true,
            _ => false,
        }
    }
}

impl Eq for BoardChoice {}

impl fmt::Debug for BoardChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Template(template) => f.debug_tuple("Template").field(&template.id).finish(),
            Self::Table => f.write_str("Table"),
        }
    }
}

/// The mark a board card draws, transcribed from figcraft's `icons/draw.rs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoardMark {
    /// The templates mark: a page with a picture and lines.
    Templates,
    /// The table mark: a grid.
    Table,
}

impl BoardMark {
    /// The SVG body of the mark, on figcraft's 16×16 grid with the origin
    /// top-left.
    ///
    /// The paint colour is `#000` throughout because GPUI's SVG path keeps
    /// only the alpha and tints with the element's text colour.
    pub fn body(self) -> &'static str {
        match self {
            Self::Templates => {
                "<rect x=\"1.5\" y=\"2.5\" width=\"13\" height=\"11\" rx=\"1.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/>\
                 <rect x=\"3.5\" y=\"4.5\" width=\"4\" height=\"4\" rx=\"0.5\" fill=\"#000\"/>\
                 <path d=\"M9.5 5.5H12.5M9.5 7.5H12.5M3.5 11H12.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\" stroke-linecap=\"round\"/>"
            }
            Self::Table => {
                "<rect x=\"1.5\" y=\"2.5\" width=\"13\" height=\"11\" rx=\"1\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/>\
                 <path d=\"M1.5 6.5H14.5M1.5 10H14.5M6 2.5V13.5M10 2.5V13.5\" stroke=\"#000\" stroke-width=\"1.1\" fill=\"none\"/>"
            }
        }
    }

    /// The mark as a standalone SVG document on a 16×16 viewBox.
    pub fn svg(self) -> String {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\" width=\"16\" height=\"16\">{}</svg>",
            self.body()
        )
    }

    /// The colour the mark is drawn in.
    pub fn color(self) -> u32 {
        theme::tokens_now().text_tertiary
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The state
// ═══════════════════════════════════════════════════════════════════════════

/// A change the picker asks the host for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoardAction {
    /// Place a board item.
    Pick(BoardChoice),
}

impl BoardAction {
    /// The engine command this action is.
    pub fn command(self) -> (&'static str, JsonValue) {
        match self {
            Self::Pick(choice) => choice.command(),
        }
    }
}

/// The picker's own state. Presentation only: never in the document.
#[derive(Clone, Default)]
pub struct BoardPickerState {
    /// Whether the popup is open.
    pub open: bool,
    /// The filter the cards are narrowed by.
    pub filter: String,
    /// Which visible card is marked, by its index in [`Self::visible`].
    pub highlight: Option<usize>,
    /// The focus handle the popup's keys arrive through.
    ///
    /// Kept across renders so the focused element stays the same element: a
    /// handle made fresh every render would be a different element each
    /// frame.
    pub focus: Option<FocusHandle>,
}

impl BoardPickerState {
    /// The state a picker starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the picker is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Open the picker, or close it if it is already open.
    pub fn toggle(&mut self) {
        if self.open {
            self.close();
        } else {
            self.open = true;
            self.filter.clear();
            self.recompute_highlight();
        }
    }

    /// Close the picker and give up the filter.
    pub fn close(&mut self) {
        self.open = false;
        self.filter.clear();
        self.highlight = None;
    }

    /// The choices the filter lets through, in the engine's order.
    pub fn visible(&self) -> Vec<BoardChoice> {
        BoardChoice::all()
            .into_iter()
            .filter(|choice| matches_filter(choice.label(), &self.filter))
            .collect()
    }

    /// The marked choice, if one is.
    pub fn highlighted(&self) -> Option<BoardChoice> {
        self.visible().get(self.highlight?).copied()
    }

    /// Whether the card at `index` (in [`Self::visible`]) is marked.
    pub fn is_highlighted(&self, index: usize) -> bool {
        self.highlight == Some(index)
    }

    /// Handle one keystroke.
    ///
    /// `key` is a printable character or a named key (`escape`, `enter`,
    /// `backspace`, `up`, `down`). Returns the change the key asks for, if it
    /// asks for one.
    pub fn handle_key(&mut self, key: &str) -> Option<BoardAction> {
        if !self.open {
            return None;
        }
        match key {
            "escape" => {
                self.close();
                None
            }
            "enter" => {
                let choice = self.highlighted()?;
                self.close();
                Some(BoardAction::Pick(choice))
            }
            "backspace" => {
                self.filter.pop();
                self.recompute_highlight();
                None
            }
            "up" => {
                self.move_highlight(-1);
                None
            }
            "down" => {
                self.move_highlight(1);
                None
            }
            _ => {
                // One printable character narrows the filter. Anything else
                // (a chord, a function key) is not the picker's.
                let mut chars = key.chars();
                match (chars.next(), chars.next()) {
                    (Some(c), None) if !c.is_control() => {
                        self.filter.push(c);
                        self.recompute_highlight();
                    }
                    _ => {}
                }
                None
            }
        }
    }

    /// Mark the first choice the filter lets through.
    fn recompute_highlight(&mut self) {
        self.highlight = if self.visible().is_empty() {
            None
        } else {
            Some(0)
        };
    }

    /// Move the mark by `delta`, staying on a visible card.
    fn move_highlight(&mut self, delta: isize) {
        let count = self.visible().len();
        if count == 0 {
            self.highlight = None;
            return;
        }
        let current = self.highlight.unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, count as isize - 1);
        self.highlight = Some(next as usize);
    }
}

/// Whether `label` contains `filter`, ignoring case.
fn matches_filter(label: &str, filter: &str) -> bool {
    if filter.is_empty() {
        return true;
    }
    label.to_lowercase().contains(&filter.to_lowercase())
}

// ═══════════════════════════════════════════════════════════════════════════
// The host
// ═══════════════════════════════════════════════════════════════════════════

/// The surface that runs the picker's choices.
///
/// The surface owns the engine: the picker asks, and the host runs the
/// choice's command through it.
pub trait BoardPickerHost: Sized + 'static {
    /// Place one board item.
    fn pick_board_item(&mut self, choice: BoardChoice, cx: &mut Context<Self>);
}

// ═══════════════════════════════════════════════════════════════════════════
// The drawing
// ═══════════════════════════════════════════════════════════════════════════

/// The width of one card.
const CARD_W: f32 = 136.0;

/// The height of one card.
const CARD_H: f32 = 104.0;

/// The height of a card's picture.
const PICTURE_H: f32 = 76.0;

/// How many cards a row holds.
const COLUMNS: usize = 3;

/// The popup's padding.
const PAD: f32 = 10.0;

/// The gap between cards.
const GAP: f32 = 8.0;

/// The height of the popup's title.
const TITLE_H: f32 = 26.0;

/// The height of the filter line.
const SEARCH_H: f32 = 24.0;

/// The popup's width: three cards, their gaps, and the padding.
const POPUP_W: f32 = COLUMNS as f32 * (CARD_W + GAP) - GAP + 2.0 * PAD;

/// The board picker: the trigger and, while open, the popup of cards.
///
/// figcraft's picker is a popover anchored to a toolbar button. Spool's is a
/// column under its trigger, for the same reason its colour picker is: it is
/// drawn inside a panel, not over a canvas, so there is nothing to float
/// over.
pub fn picker<T: BoardPickerHost>(
    state: Rc<RefCell<BoardPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let open = state.borrow().open;
    let focus = state
        .borrow_mut()
        .focus
        .get_or_insert_with(|| cx.focus_handle())
        .clone();
    let trigger = trigger(open, state.clone(), focus.clone(), cx);
    if !open {
        return trigger;
    }
    let keys = state.clone();
    let mut root = div()
        .id("board-picker")
        .debug_selector(|| "board-picker".to_owned())
        .flex()
        .flex_col()
        .items_start()
        .gap_2()
        .track_focus(&focus)
        .on_key_down(cx.listener(move |host, event: &KeyDownEvent, _window, cx| {
            let action = keys.borrow_mut().handle_key(&typed_key(event));
            if let Some(BoardAction::Pick(choice)) = action {
                host.pick_board_item(choice, cx);
            }
            cx.notify();
        }))
        .child(trigger)
        .child(popup(Rc::clone(&state), cx));
    if state.borrow().highlight.is_none() {
        root = root.child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("No matching board"),
        );
    }
    root.into_any_element()
}

/// The key a keystroke types: its character when it has one, else its name.
fn typed_key(event: &KeyDownEvent) -> String {
    let keystroke = &event.keystroke;
    let chord = keystroke.modifiers.control || keystroke.modifiers.platform;
    match &keystroke.key_char {
        Some(text) if !chord => text.clone(),
        _ => keystroke.key.clone(),
    }
}

/// The templates button.
fn trigger<T: BoardPickerHost>(
    open: bool,
    state: Rc<RefCell<BoardPickerState>>,
    focus: FocusHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    div()
        .id("board-picker-trigger")
        .debug_selector(|| "board-picker-trigger".to_owned())
        .flex()
        .items_center()
        .gap_1()
        .px(px(8.0))
        .py(px(5.0))
        .rounded_sm()
        .bg(rgb(if open {
            theme::tokens_now().hover
        } else {
            theme::tokens_now().bg
        }))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(mark(BoardMark::Templates, 16.0))
        .child("Templates")
        .on_click(cx.listener(move |_host, _event, window, cx| {
            focus.focus(window, cx);
            state.borrow_mut().toggle();
            cx.notify();
        }))
        .into_any_element()
}

/// The popup: the title, the filter line and the grid of cards.
fn popup<T: BoardPickerHost>(
    state: Rc<RefCell<BoardPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let filter = state.borrow().filter.clone();
    let visible = state.borrow().visible();
    let marked = state.borrow().highlight;
    let mut grid = div().flex().flex_wrap().gap_2().mt(px(GAP));
    for (index, choice) in visible.iter().enumerate() {
        grid = grid.child(card(
            *choice,
            index,
            marked == Some(index),
            state.clone(),
            cx,
        ));
    }
    let mut popup = div()
        .flex()
        .flex_col()
        .w(px(POPUP_W))
        .p(px(PAD))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .child(
            div()
                .flex()
                .items_center()
                .h(px(TITLE_H))
                .px(px(2.0))
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child("Templates"),
        )
        .child(filter_line(&filter))
        .child(grid);
    if visible.is_empty() {
        popup = popup.child(
            div()
                .mt(px(GAP))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("No matching board"),
        );
    }
    popup.into_any_element()
}

/// The filter line: what has been typed, or what can be.
fn filter_line(filter: &str) -> AnyElement {
    let (text, color) = if filter.is_empty() {
        (
            "Search templates".to_owned(),
            theme::tokens_now().text_tertiary,
        )
    } else {
        (filter.to_owned(), theme::tokens_now().text)
    };
    div()
        .h(px(SEARCH_H))
        .w(px(POPUP_W - 2.0 * PAD))
        .px(px(6.0))
        .flex()
        .items_center()
        .rounded_sm()
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(color))
        .child(text)
        .into_any_element()
}

/// One card: its mark over its label.
fn card<T: BoardPickerHost>(
    choice: BoardChoice,
    index: usize,
    marked: bool,
    state: Rc<RefCell<BoardPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let selector = format!("board-choice-{index}");
    let picture = div()
        .mx(px(4.0))
        .mt(px(4.0))
        .w(px(CARD_W - 8.0))
        .h(px(PICTURE_H))
        .rounded_sm()
        .bg(board_page())
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .flex()
        .items_center()
        .justify_center()
        .child(mark(choice.mark(), 32.0));
    let mut card = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .flex()
        .flex_col()
        .w(px(CARD_W))
        .h(px(CARD_H))
        .rounded_md()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |host, _event, _window, cx| {
            state.borrow_mut().close();
            host.pick_board_item(choice, cx);
        }))
        .child(picture)
        .child(
            div()
                .px(px(6.0))
                .mt(px(6.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text))
                .child(choice.label()),
        );
    if marked {
        card = card
            .bg(rgb(theme::tokens_now().selected_row))
            .border_1()
            .border_color(rgb(theme::tokens_now().accent));
    }
    card.into_any_element()
}

/// A mark, drawn from its SVG body at `size_px`.
fn mark(mark: BoardMark, size_px: f32) -> AnyElement {
    svg()
        .data(mark.svg().as_bytes())
        .w(px(size_px))
        .h(px(size_px))
        .text_color(rgb(mark.color()))
        .flex_shrink_0()
        .into_any_element()
}

/// The board page's colour, as the picture box draws it.
fn board_page() -> gpui::Rgba {
    let [r, g, b, a] = figcraft_doc::BOARD_PAGE.to_rgba8();
    gpui::rgba(u32::from_be_bytes([r, g, b, a]))
}

// ═══════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choices_are_the_engines_templates_and_a_table() {
        let choices = BoardChoice::all();
        assert_eq!(choices.len(), TEMPLATES.len() + 1);
        for (index, template) in TEMPLATES.iter().enumerate() {
            assert_eq!(choices[index], BoardChoice::Template(template));
            assert_eq!(choices[index].label(), template.name);
            assert_eq!(choices[index].mark(), BoardMark::Templates);
        }
        assert_eq!(*choices.last().unwrap(), BoardChoice::Table);
        assert_eq!(choices.last().unwrap().label(), "Table");
        assert_eq!(choices.last().unwrap().mark(), BoardMark::Table);
    }

    #[test]
    fn the_current_choice_is_marked() {
        let mut state = BoardPickerState::new();
        assert!(!state.is_open());
        state.toggle();
        assert!(state.is_open());
        assert!(state.is_highlighted(0));
        assert_eq!(
            state.highlighted(),
            Some(BoardChoice::Template(&TEMPLATES[0]))
        );

        state.handle_key("down");
        assert!(state.is_highlighted(1));
        assert!(!state.is_highlighted(0));
        state.handle_key("up");
        assert!(state.is_highlighted(0));
        // Up from the first card stays on it.
        state.handle_key("up");
        assert!(state.is_highlighted(0));
    }

    #[test]
    fn typing_filters_the_choices() {
        let mut state = BoardPickerState::new();
        state.toggle();
        for key in ["k", "a", "n"] {
            state.handle_key(key);
        }
        assert_eq!(state.filter, "kan");
        assert_eq!(state.visible(), vec![BoardChoice::Template(&TEMPLATES[4])]);
        assert_eq!(state.visible()[0].label(), "Kanban board");
        assert!(state.is_highlighted(0));

        // Backspace widens it again.
        state.handle_key("backspace");
        assert_eq!(state.filter, "ka");
        assert_eq!(state.visible().len(), 1, "only the Kanban board has ka");

        // Case does not matter.
        state.filter = "KAN".to_owned();
        assert_eq!(state.visible().len(), 1);

        // The table is its own choice, and it filters too.
        state.filter = "table".to_owned();
        assert_eq!(state.visible(), vec![BoardChoice::Table]);

        // Nothing matching: no card is marked, so Enter picks nothing.
        state.filter = "zzz".to_owned();
        state.recompute_highlight();
        assert!(state.visible().is_empty());
        assert_eq!(state.highlight, None);
        assert_eq!(state.handle_key("enter"), None);
    }

    #[test]
    fn a_picked_choice_is_the_engines_command() {
        let (id, params) = BoardChoice::Template(&TEMPLATES[0]).command();
        assert_eq!(id, "board.template");
        assert_eq!(params, json!({ "name": "retrospective" }));

        let (id, params) = BoardChoice::Table.command();
        assert_eq!(id, "board.table");
        assert_eq!(params, json!({}));

        // Enter picks the marked card and closes the picker.
        let mut state = BoardPickerState::new();
        state.toggle();
        let action = state.handle_key("enter");
        assert_eq!(
            action,
            Some(BoardAction::Pick(BoardChoice::Template(&TEMPLATES[0])))
        );
        assert_eq!(
            action.unwrap().command(),
            ("board.template", json!({ "name": "retrospective" }))
        );
        assert!(!state.is_open());

        // Escape closes without picking.
        state.toggle();
        assert_eq!(state.handle_key("escape"), None);
        assert!(!state.is_open());
    }

    #[test]
    fn a_closed_picker_takes_no_keys() {
        let mut state = BoardPickerState::new();
        assert_eq!(state.handle_key("k"), None);
        assert!(state.filter.is_empty());
    }

    #[test]
    fn every_template_has_a_mark_and_a_label() {
        for choice in BoardChoice::all() {
            assert!(!choice.label().is_empty());
            assert!(!choice.description().is_empty());
            assert!(choice.mark().svg().starts_with("<svg"));
            assert_eq!(choice.command().0.starts_with("board."), true);
        }
    }
}
