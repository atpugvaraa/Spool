//! The Frame tool's preset panel: frame sizes by category.
//!
//! Ported from figcraft's `ui-egui/src/panels/frame_presets.rs`. The reference
//! is the specification: the categories come from the engine's `FRAME_PRESETS`
//! in their own order, the first category starts open, a category row is 32 px
//! and a preset row 28 px, and clicking a preset creates a frame of that size
//! beside the page's frames and returns to the Move tool.
//!
//! # The engine owns the document
//!
//! Nothing here changes a document directly. One click is a list of engine
//! commands ([`FramePresetAction::commands`]) run through `Session::execute`
//! by the surface that hosts the panel: `frame.create` with the preset's name,
//! then `tool.set` back to Move, then `view.zoomSelection` so the new frame is
//! in view. "New from selection" is `object.frameSelection`, then Move.
//!
//! # The source boundary
//!
//! A frame made from a preset is new content, and the save path already
//! authors new content: `source_edits::Plan::plan_drawn` maps
//! `NodeKind::Frame` to the manifest kind `frame`, authors a `div` carrying the
//! frame's position and size, and records its identity in `lamine.yaml`. A
//! preset frame can therefore be written back, and the panel needs no
//! read-only warning for it.
//!
//! # What is not here
//!
//! No [`Fold`](crate::inspector::fold::Fold) and no
//! [`TextDraft`](crate::inspector::draft::TextDraft): this panel shows no
//! selection value with three states and has no typed field. The one
//! selection-dependent control is "New from selection", whose disabled reason
//! is a sentence rather than a folded value.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::cmd::create::FRAME_PRESETS;
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, FontWeight, SharedString};
use serde_json::{json, Value};

use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// One frame preset: its name and the size it creates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Preset {
    /// The engine's name for the preset, which is what `frame.create` takes.
    pub name: &'static str,
    /// The frame's width, in points.
    pub width: f64,
    /// The frame's height, in points.
    pub height: f64,
}

/// One category of presets, in the engine's order.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetCategory {
    /// The category's name, as the engine spells it.
    pub name: &'static str,
    /// Its presets, in the engine's order.
    pub presets: Vec<Preset>,
}

/// The preset categories, grouped from the engine's own list.
///
/// The engine is the only source: the panel never keeps a second copy of the
/// sizes, so a preset added there shows up here without an edit.
pub fn categories() -> Vec<PresetCategory> {
    let mut out: Vec<PresetCategory> = Vec::new();
    for &(category, name, width, height) in FRAME_PRESETS {
        let preset = Preset {
            name,
            width,
            height,
        };
        match out.last_mut() {
            Some(last) if last.name == category => last.presets.push(preset),
            _ => out.push(PresetCategory {
                name: category,
                presets: vec![preset],
            }),
        }
    }
    out
}

/// Whether a category starts open: only the first one does, as in figcraft.
pub fn opens_by_default(category: &str) -> bool {
    FRAME_PRESETS
        .first()
        .is_some_and(|(first, ..)| *first == category)
}

/// Why "New from selection" cannot frame the selection, if it cannot.
///
/// figcraft's own rule: the selection is layers on a page, none of them a
/// section, and none of them inside a locked structure. Each refusal says
/// which part of the rule failed, so a disabled button is never a dead end.
pub fn frame_selection_disabled(doc: &Document, selection: &[NodeId]) -> Option<&'static str> {
    if selection.is_empty() {
        return Some("Select a layer to frame");
    }
    for id in selection {
        match doc.node(*id) {
            None => return Some("The selected layer no longer exists"),
            Some(node) if node.parent.is_none() => return Some("A page cannot go in a frame"),
            Some(node) if matches!(node.kind, NodeKind::Section { .. }) => {
                return Some("Sections cannot go in a frame");
            }
            Some(_) => {}
        }
    }
    let locked = figcraft_engine::cmd::edit::roots(doc, selection)
        .into_iter()
        .filter_map(|id| doc.node(id).and_then(|node| node.parent))
        .any(|parent| figcraft_engine::components::structure_locked(doc, parent));
    if locked {
        return Some("The layer is locked");
    }
    None
}

/// What the panel shows: the categories, and whether the selection can be
/// framed.
#[derive(Clone, Debug, PartialEq)]
pub struct FramePresetsModel {
    /// The categories, in the engine's order.
    pub categories: Vec<PresetCategory>,
    /// Why "New from selection" is disabled. `None` means it is enabled.
    pub frame_selection_disabled: Option<&'static str>,
}

impl FramePresetsModel {
    /// The panel's model for a document and a selection.
    pub fn read(doc: &Document, selection: &[NodeId]) -> Self {
        Self {
            categories: categories(),
            frame_selection_disabled: frame_selection_disabled(doc, selection),
        }
    }
}

impl Default for FramePresetsModel {
    /// The model before a document is read: every category, and a button that
    /// says what it waits for rather than pretending it can frame nothing.
    fn default() -> Self {
        Self {
            categories: categories(),
            frame_selection_disabled: Some("Select a layer to frame"),
        }
    }
}

/// The panel's own state: which categories are open.
///
/// A map rather than a set of closed ones, because a category's default is
/// open only for the first: the map remembers the ones the user changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FramePresetsState {
    /// The categories whose open/closed state the user changed.
    open: BTreeMap<&'static str, bool>,
}

impl FramePresetsState {
    /// The state a panel starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a category is open.
    pub fn is_open(&self, category: &str) -> bool {
        self.open
            .get(category)
            .copied()
            .unwrap_or_else(|| opens_by_default(category))
    }

    /// Open a closed category, or close an open one.
    pub fn toggle(&mut self, category: &'static str) {
        let open = self.is_open(category);
        self.open.insert(category, !open);
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// A change the panel asks the surface to run.
#[derive(Clone, Debug, PartialEq)]
pub enum FramePresetAction {
    /// Frame the selection in a new frame.
    FrameSelection,
    /// Create a frame from a preset.
    CreatePreset(&'static str),
}

impl FramePresetAction {
    /// The engine's command ids and parameters for this click, in order.
    ///
    /// The first command is the click's own; the rest follow it only when it
    /// succeeds, so a framing that failed keeps the Frame tool (its error is
    /// what the user needs to see), exactly as figcraft keeps it.
    pub fn commands(&self) -> Vec<(String, Value)> {
        match self {
            Self::FrameSelection => vec![
                ("object.frameSelection".to_owned(), json!({})),
                ("tool.set".to_owned(), json!({ "tool": "move" })),
            ],
            Self::CreatePreset(name) => vec![
                ("frame.create".to_owned(), json!({ "preset": name })),
                ("tool.set".to_owned(), json!({ "tool": "move" })),
                ("view.zoomSelection".to_owned(), json!({})),
            ],
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface that hosts the frame-preset panel must be able to do.
///
/// The panel draws and asks; the surface owns the engine and runs the
/// commands. The panel never touches the document itself, so the engine's
/// command surface stays the one operation boundary.
pub trait FramePresetsHost: Sized + 'static {
    /// Run one click through the engine.
    fn run_frame_preset_action(&mut self, action: FramePresetAction, cx: &mut Context<Self>);
}

/// The Frame tool's panel, as an element.
///
/// Everything it needs is passed in: the model to show, the panel's own state,
/// and the surface that runs the commands. It returns an element, so a tool
/// panel can put it where the Frame tool lives and a test can put it in a
/// window on its own.
pub fn section<T: FramePresetsHost>(
    model: &FramePresetsModel,
    state: &Rc<RefCell<FramePresetsState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut column = div()
        .flex()
        .flex_col()
        .gap_1()
        .w_full()
        .px(px(14.0))
        .py(px(12.0));
    column = column.child(
        div()
            .flex()
            .items_center()
            .h(px(28.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme::tokens_now().text))
            .child("Frame"),
    );
    column = column.child(new_from_selection(model, cx));
    for category in &model.categories {
        column = column.child(category_row(category, state, cx));
        if state.borrow().is_open(category.name) {
            for preset in &category.presets {
                column = column.child(preset_row(preset, cx));
            }
        }
    }
    column.into_any_element()
}

/// The "New from selection" button, with the reason when it is disabled.
fn new_from_selection<T: FramePresetsHost>(
    model: &FramePresetsModel,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let disabled = model.frame_selection_disabled;
    let mut button = div()
        .id("frame-new-from-selection")
        .debug_selector(|| "frame-new-from-selection".to_owned())
        .flex()
        .items_center()
        .w_full()
        .px(px(10.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_size(px(11.0))
        .text_color(rgb(if disabled.is_some() {
            theme::tokens_now().text_tertiary
        } else {
            theme::tokens_now().text
        }))
        .child("New from selection");
    if disabled.is_none() {
        button = button
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(|host, _event, _window, cx| {
                host.run_frame_preset_action(FramePresetAction::FrameSelection, cx);
            }));
    }
    let mut block = div().flex().flex_col().gap_1().child(button);
    if let Some(reason) = disabled {
        block = block.child(
            div()
                .id("frame-new-from-selection-reason")
                .debug_selector(|| "frame-new-from-selection-reason".to_owned())
                .text_size(px(10.0))
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(reason),
        );
    }
    block
}

/// One category: its chevron and name, the click that opens or closes it.
fn category_row<T: FramePresetsHost>(
    category: &PresetCategory,
    state: &Rc<RefCell<FramePresetsState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let name = category.name;
    let open = state.borrow().is_open(name);
    let shared = Rc::clone(state);
    div()
        .id(SharedString::from(format!("frame-preset-category-{name}")))
        .debug_selector(move || format!("frame-preset-category-{name}"))
        .flex()
        .items_center()
        .gap_1()
        .w_full()
        .h(px(32.0))
        .px(px(8.0))
        .rounded_md()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(
            div()
                .w(px(10.0))
                .text_size(px(10.0))
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(if open { "▾" } else { "▸" }),
        )
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child(name),
        )
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            shared.borrow_mut().toggle(name);
            cx.notify();
        }))
}

/// One preset: its name, its size, and the click that creates it.
fn preset_row<T: FramePresetsHost>(preset: &Preset, cx: &mut Context<T>) -> impl IntoElement {
    let name = preset.name;
    let size = format!(
        "{}×{}",
        number_label(preset.width),
        number_label(preset.height)
    );
    div()
        .id(SharedString::from(format!("frame-preset-{name}")))
        .debug_selector(move || format!("frame-preset-{name}"))
        .flex()
        .items_center()
        .w_full()
        .h(px(28.0))
        .pl(px(26.0))
        .pr(px(8.0))
        .rounded_md()
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(
            div()
                .flex_1()
                .text_size(px(11.0))
                .text_color(rgb(theme::tokens_now().text))
                .child(name),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(size),
        )
        .on_click(cx.listener(move |host, _event, _window, cx| {
            host.run_frame_preset_action(FramePresetAction::CreatePreset(name), cx);
        }))
}

// ═══════════════════════════════════════════════════════════════════════════
// Words
// ═══════════════════════════════════════════════════════════════════════════

/// A length as figcraft shows it: two decimals at most, and no decimal point
/// when the value is whole.
pub fn number_label(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-9 {
        format!("{}", rounded.round() as i64)
    } else {
        format!("{rounded}")
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_engine::Session;
    use gpui::{point, size, Entity, IntoElement, Render, TestAppContext, VisualTestContext};

    // ── The model ──────────────────────────────────────────────────────────

    #[test]
    fn the_categories_group_the_engines_presets_in_their_own_order() {
        let categories = categories();
        let flat: Vec<(&str, &str, f64, f64)> = categories
            .iter()
            .flat_map(|category| {
                category
                    .presets
                    .iter()
                    .map(move |preset| (category.name, preset.name, preset.width, preset.height))
            })
            .collect();
        assert_eq!(
            flat,
            FRAME_PRESETS.to_vec(),
            "every preset, in the engine's order, under its own category"
        );
        let mut names: Vec<&str> = categories.iter().map(|category| category.name).collect();
        let mut unique = names.clone();
        unique.dedup();
        assert_eq!(names, unique, "a category is one run, not several");
        names.dedup();
        assert_eq!(
            categories[0].name, FRAME_PRESETS[0].0,
            "the first category is the engine's first"
        );
    }

    #[test]
    fn only_the_first_category_starts_open() {
        let categories = categories();
        let mut state = FramePresetsState::new();
        assert!(state.is_open(categories[0].name), "the first starts open");
        for category in &categories[1..] {
            assert!(
                !state.is_open(category.name),
                "{} starts closed",
                category.name
            );
        }
        state.toggle(categories[0].name);
        assert!(!state.is_open(categories[0].name), "a click closes it");
        state.toggle(categories[0].name);
        assert!(state.is_open(categories[0].name), "and opens it again");
        state.toggle(categories[1].name);
        assert!(state.is_open(categories[1].name), "a closed one opens");
    }

    // ── The commands ───────────────────────────────────────────────────────

    #[test]
    fn a_preset_click_creates_the_frame_and_returns_to_move() {
        let commands = FramePresetAction::CreatePreset("iPhone 17").commands();
        assert_eq!(
            commands,
            vec![
                ("frame.create".to_owned(), json!({ "preset": "iPhone 17" })),
                ("tool.set".to_owned(), json!({ "tool": "move" })),
                ("view.zoomSelection".to_owned(), json!({})),
            ]
        );
    }

    #[test]
    fn new_from_selection_frames_it_and_returns_to_move() {
        assert_eq!(
            FramePresetAction::FrameSelection.commands(),
            vec![
                ("object.frameSelection".to_owned(), json!({})),
                ("tool.set".to_owned(), json!({ "tool": "move" })),
            ]
        );
    }

    #[test]
    fn the_engine_makes_a_frame_of_the_presets_size() {
        let mut doc = Document::new("test");
        doc.add_page("Page 1");
        let mut session = Session::with_document(doc);
        let page = session.page().expect("a page");
        let commands = FramePresetAction::CreatePreset("iPhone 17").commands();
        let (command, params) = &commands[0];
        session
            .execute(command, params)
            .expect("the engine creates the frame");
        let doc = session.doc().expect("a document");
        let frame = doc
            .subtree(page)
            .into_iter()
            .filter_map(|id| doc.node(id))
            .find(|node| node.name == "iPhone 17")
            .expect("the frame is on the page");
        assert_eq!(frame.kind, NodeKind::Frame);
        assert_eq!((frame.width, frame.height), (402.0, 874.0));
        assert_eq!(frame.parent, Some(page));
    }

    // ── The selection rule ────────────────────────────────────────────────

    fn document_with_rectangle() -> (Document, NodeId) {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let id = doc
            .create(page, NodeKind::Rectangle, "Hero", 0.0, 0.0, 100.0, 100.0)
            .expect("a rectangle");
        (doc, id)
    }

    #[test]
    fn a_layer_on_a_page_can_be_framed() {
        let (doc, id) = document_with_rectangle();
        assert_eq!(frame_selection_disabled(&doc, &[id]), None);
    }

    #[test]
    fn nothing_selected_says_what_to_do() {
        let doc = Document::new("test");
        assert_eq!(
            frame_selection_disabled(&doc, &[]),
            Some("Select a layer to frame")
        );
    }

    #[test]
    fn a_section_cannot_go_in_a_frame() {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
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
            .expect("a section");
        assert_eq!(
            frame_selection_disabled(&doc, &[section]),
            Some("Sections cannot go in a frame")
        );
    }

    #[test]
    fn a_page_cannot_go_in_a_frame() {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        assert_eq!(
            frame_selection_disabled(&doc, &[page]),
            Some("A page cannot go in a frame")
        );
    }

    #[test]
    fn a_size_reads_as_figcraft_shows_it() {
        assert_eq!(number_label(402.0), "402");
        assert_eq!(number_label(744.5), "744.5");
        assert_eq!(number_label(187.0), "187");
    }

    // ── The panel, in a window ────────────────────────────────────────────

    /// A host for the panel in a window: it draws the panel and remembers what
    /// the panel asked for.
    struct Host {
        model: FramePresetsModel,
        state: Rc<RefCell<FramePresetsState>>,
        asked: Rc<RefCell<Vec<FramePresetAction>>>,
    }

    impl Host {
        fn new(model: FramePresetsModel) -> Self {
            Self {
                model,
                state: Rc::new(RefCell::new(FramePresetsState::new())),
                asked: Rc::new(RefCell::new(Vec::new())),
            }
        }
    }

    impl FramePresetsHost for Host {
        fn run_frame_preset_action(&mut self, action: FramePresetAction, cx: &mut Context<Self>) {
            self.asked.borrow_mut().push(action);
            cx.notify();
        }
    }

    impl Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            let model = self.model.clone();
            let state = Rc::clone(&self.state);
            section(&model, &state, cx)
        }
    }

    /// Open a window with the panel in it, over the given model.
    fn open_panel(
        cx: &mut TestAppContext,
        model: FramePresetsModel,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        crate::engine::ui::test_window(cx, |_, _| Host::new(model))
    }

    /// Draw the panel in a window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(260.0), px(700.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// The bounds of an element the panel draws.
    fn bounds(
        window: &mut VisualTestContext,
        selector: &'static str,
    ) -> gpui::Bounds<gpui::Pixels> {
        window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the panel draws {selector}"))
    }

    #[gpui::test]
    fn the_panel_draws_the_first_category_open_and_a_click_asks_for_its_frame(
        cx: &mut TestAppContext,
    ) {
        let (doc, id) = document_with_rectangle();
        let model = FramePresetsModel::read(&doc, &[id]);
        let (root, window) = open_panel(cx, model);
        draw(&root, window);

        assert!(
            window.debug_bounds("frame-new-from-selection").is_some(),
            "the panel offers to frame the selection"
        );
        assert!(
            window
                .debug_bounds("frame-new-from-selection-reason")
                .is_none(),
            "an enabled button says nothing"
        );
        assert!(
            window.debug_bounds("frame-preset-category-Phone").is_some(),
            "the first category is drawn"
        );
        assert!(
            window.debug_bounds("frame-preset-iPhone 17").is_some(),
            "and it starts open"
        );
        assert!(
            window.debug_bounds("frame-preset-iPad mini 8.3").is_none(),
            "the second category starts closed"
        );

        let row = bounds(window, "frame-preset-iPhone 17");
        window.simulate_click(row.center(), gpui::Modifiers::none());
        window.run_until_parked();

        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(
            asked,
            vec![FramePresetAction::CreatePreset("iPhone 17")],
            "the click asks for that preset's frame"
        );
        assert_eq!(
            asked[0].commands()[0],
            ("frame.create".to_owned(), json!({ "preset": "iPhone 17" }))
        );
    }

    #[gpui::test]
    fn a_category_click_opens_and_closes_it(cx: &mut TestAppContext) {
        let (doc, id) = document_with_rectangle();
        let model = FramePresetsModel::read(&doc, &[id]);
        let (root, window) = open_panel(cx, model);
        draw(&root, window);

        let row = bounds(window, "frame-preset-category-Tablet");
        window.simulate_click(row.center(), gpui::Modifiers::none());
        window.run_until_parked();
        assert!(
            window.debug_bounds("frame-preset-iPad mini 8.3").is_some(),
            "a click opens the category"
        );

        let row = bounds(window, "frame-preset-category-Tablet");
        window.simulate_click(row.center(), gpui::Modifiers::none());
        window.run_until_parked();
        assert!(
            window.debug_bounds("frame-preset-iPad mini 8.3").is_none(),
            "a second click closes it"
        );
    }

    #[gpui::test]
    fn new_from_selection_says_why_it_is_disabled(cx: &mut TestAppContext) {
        let doc = Document::new("test");
        let model = FramePresetsModel::read(&doc, &[]);
        let (root, window) = open_panel(cx, model);
        draw(&root, window);

        assert!(
            window.debug_bounds("frame-new-from-selection").is_some(),
            "the button is drawn even when it cannot act"
        );
        assert!(
            window
                .debug_bounds("frame-new-from-selection-reason")
                .is_some(),
            "and it says why"
        );

        // A disabled button asks for nothing.
        let button = bounds(window, "frame-new-from-selection");
        window.simulate_click(button.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert!(asked.is_empty(), "a disabled button sends no command");
    }
}
