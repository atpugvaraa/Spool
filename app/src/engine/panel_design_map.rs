//! The design-system map: which components use which as nested instances, which use them, and
//! which lack a description or a documentation link.
//!
//! figcraft's `crates/ui-egui/src/panels/design_map.rs` is the specification. It draws two lists
//! from [`figcraft_engine::components::dependency_map`] (the `component.map` command): a check
//! list of the components missing documentation, and every component with the components it
//! uses and those using it. A row selects its component, on its page, and zooms to it.
//!
//! # What this module owns
//!
//! 1. **The model.** [`DesignMap`] reads the engine's [`Document`] and the selection into the
//!    rows the panel draws, so the reading can be tested without a window.
//! 2. **The panel.** [`design_map_section`] draws those rows and asks the host to reveal the
//!    component a row was clicked on.
//!
//! # Commands, not mutations
//!
//! A click is a [`DesignMapAction`], and an action is the engine's own commands: `select.set`
//! with the component, then `view.zoomSelection` -- figcraft's own pair, in its own order.
//! Nothing here writes to a [`Document`] directly, so a click in the panel and the same click
//! from the CLI or an agent run the same commands.

use figcraft_doc::{Document, NodeId};
use figcraft_engine::components::{dependency_map, MapEntry, NO_DESCRIPTION, NO_DOCS_URL};
use gpui::prelude::*;
use gpui::{
    div, px, rgb, AnyElement, Context, FontWeight, IntoElement, ParentElement, SharedString, Styled,
};
use serde_json::{json, Value};

use crate::theme;

// ---------------------------------------------------------------------------
// The words
// ---------------------------------------------------------------------------
//
// figcraft's labels, word for word.

/// The panel's title.
pub const DESIGN_SYSTEM_MAP: &str = "Design system map";
/// The heading over the components missing documentation.
pub const MISSING_DOCUMENTATION: &str = "Missing documentation";
/// The heading over every component and its links.
pub const DEPENDENCIES: &str = "Dependencies";
/// The empty state of a file with no components.
pub const NO_COMPONENTS: &str = "No components in this file yet.";
/// The check list's empty state.
pub const ALL_DOCUMENTED: &str = "Every component has a description and a documentation link.";
/// What a component lacks, when it lacks both.
pub const NO_DESCRIPTION_OR_DOCS: &str = "No description or documentation link";
/// What a component lacks, when it has a documentation link but no description.
pub const NO_DESCRIPTION_TEXT: &str = "No description";
/// What a component lacks, when it has a description but no documentation link.
pub const NO_DOCS_TEXT: &str = "No documentation link";
/// A component that uses nothing and is used by nothing.
pub const NO_LINKS: &str = "Uses no components, and none use it";
/// What a row does when it is clicked.
pub const SELECT_THIS_COMPONENT: &str = "Select this component";

/// The separator between a component's two link phrases.
const LINK_SEPARATOR: &str = " · ";

/// One row's height, as figcraft draws it.
pub const ROW_H: f32 = 36.0;

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// One row of either list: a component, and the line under it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapRow {
    /// The component or component set.
    pub id: NodeId,
    /// Its name.
    pub name: String,
    /// What the row says under the name.
    pub detail: String,
    /// Whether the component is selected.
    pub selected: bool,
}

impl MapRow {
    /// What hovering the row says: its full detail, then what a click does.
    ///
    /// figcraft shows the detail again only when the line was cut short; GPUI's text is
    /// truncated by the layout, so the full detail is always carried here.
    pub fn tip(&self) -> String {
        format!("{}\n{}", self.detail, SELECT_THIS_COMPONENT)
    }
}

/// The two lists the panel draws.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DesignMap {
    /// The components missing documentation, with what each lacks.
    pub undocumented: Vec<MapRow>,
    /// Every component, with what it uses and what uses it.
    pub dependencies: Vec<MapRow>,
}

impl DesignMap {
    /// The map of a document and a selection.
    ///
    /// figcraft skips the components of enabled libraries: a library's components are
    /// documented where the library lives, and this file cannot edit them.
    pub fn read(doc: &Document, selection: &[NodeId]) -> Self {
        let mut map = Self::default();
        for entry in dependency_map(doc)
            .into_iter()
            .filter(|entry| !doc.is_remote(entry.id))
        {
            let Some(name) = doc.node(entry.id).map(|node| node.name.clone()) else {
                continue;
            };
            let selected = selection.contains(&entry.id);
            if let Some(detail) = missing_detail(&entry) {
                map.undocumented.push(MapRow {
                    id: entry.id,
                    name: name.clone(),
                    detail,
                    selected,
                });
            }
            map.dependencies.push(MapRow {
                id: entry.id,
                name,
                detail: links(doc, &entry),
                selected,
            });
        }
        map
    }

    /// Whether the file holds no component at all.
    pub fn is_empty(&self) -> bool {
        self.dependencies.is_empty()
    }

    /// The row for `id`, from either list.
    pub fn row(&self, id: NodeId) -> Option<&MapRow> {
        self.undocumented
            .iter()
            .chain(self.dependencies.iter())
            .find(|row| row.id == id)
    }
}

/// What a component lacks, in figcraft's words, or `None` when it is documented.
fn missing_detail(entry: &MapEntry) -> Option<String> {
    let missing = match (
        entry.missing.contains(&NO_DESCRIPTION),
        entry.missing.contains(&NO_DOCS_URL),
    ) {
        (true, true) => NO_DESCRIPTION_OR_DOCS,
        (true, false) => NO_DESCRIPTION_TEXT,
        (false, true) => NO_DOCS_TEXT,
        (false, false) => return None,
    };
    Some(missing.to_owned())
}

/// The line under a component: what it uses and what uses it.
fn links(doc: &Document, entry: &MapEntry) -> String {
    let mut links = Vec::new();
    if !entry.uses.is_empty() {
        links.push(format!("Uses {}", names(doc, &entry.uses)));
    }
    if !entry.used_by.is_empty() {
        links.push(format!("Used by {}", names(doc, &entry.used_by)));
    }
    if links.is_empty() {
        NO_LINKS.to_owned()
    } else {
        links.join(LINK_SEPARATOR)
    }
}

/// The names of `ids`, in the engine's order, as one phrase.
fn names(doc: &Document, ids: &[NodeId]) -> String {
    ids.iter()
        .filter_map(|id| doc.node(*id))
        .map(|node| node.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

// ---------------------------------------------------------------------------
// The changes the panel can ask for
// ---------------------------------------------------------------------------

/// What clicking a row asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesignMapAction {
    /// Select the component, on its page, and zoom to it.
    Reveal {
        /// The component or component set.
        id: NodeId,
    },
}

impl DesignMapAction {
    /// The engine's commands for this action, in the order they run.
    ///
    /// figcraft's own pair: the selection, then the zoom that follows it.
    pub fn commands(self) -> [(&'static str, Value); 2] {
        match self {
            Self::Reveal { id } => [
                ("select.set", json!({ "ids": [id.0] })),
                ("view.zoomSelection", json!({})),
            ],
        }
    }
}

/// What a surface that hosts the design map must be able to do.
///
/// The panel draws and asks; the surface owns the engine and runs the commands. The panel
/// never touches the document itself, so the engine's command surface stays the one operation
/// boundary.
pub trait DesignMapHost: Sized + 'static {
    /// Run a design map change through the engine.
    fn run_design_map_action(&mut self, action: DesignMapAction, cx: &mut Context<Self>);
}

// ---------------------------------------------------------------------------
// The panel
// ---------------------------------------------------------------------------

/// The design map, as an element.
///
/// Everything it needs is passed in: the model to draw and the surface that runs a click. It
/// returns an element, so the Inspector can put it in a section of its own and a test can put
/// it in a window on its own.
///
/// figcraft's order is kept exactly: the empty state, the check list under its heading, a
/// separator, then the dependencies under theirs.
pub fn design_map_section<T: DesignMapHost>(model: &DesignMap, cx: &mut Context<T>) -> AnyElement {
    let mut column = swiftui_rs::prelude::VStack::new().spacing(4.0).stretch();

    if model.is_empty() {
        return column
            .child(hint(NO_COMPONENTS, "design-map-empty"))
            .into_any_element();
    }

    column = column.child(title(
        MISSING_DOCUMENTATION,
        "design-map-undocumented-title",
    ));
    if model.undocumented.is_empty() {
        column = column.child(hint(ALL_DOCUMENTED, "design-map-all-documented"));
    }
    for row in &model.undocumented {
        column = column.child(row_element("check", row, cx));
    }
    column = column
        .child(
            div()
                .id("design-map-separator")
                .debug_selector(|| "design-map-separator".to_owned())
                .my(px(4.0))
                .h(px(1.0))
                .w_full()
                .bg(rgb(theme::tokens_now().border)),
        )
        .child(title(DEPENDENCIES, "design-map-dependencies-title"));
    for row in &model.dependencies {
        column = column.child(row_element("link", row, cx));
    }
    column.into_any_element()
}

/// A heading over one of the two lists.
fn title(text: &'static str, selector: &'static str) -> AnyElement {
    div()
        .id(SharedString::from(selector))
        .debug_selector(move || selector.to_owned())
        .px(px(6.0))
        .py(px(2.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(theme::tokens_now().text))
        .child(text)
        .into_any_element()
}

/// A sentence where a list would be.
fn hint(text: &'static str, selector: &'static str) -> AnyElement {
    div()
        .id(SharedString::from(selector))
        .debug_selector(move || selector.to_owned())
        .px(px(6.0))
        .py(px(2.0))
        .text_size(px(10.0))
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text)
        .into_any_element()
}

/// One two-line row: the component's name, and its detail under it.
///
/// `salt` keeps the two lists' rows apart: a component missing documentation is listed twice,
/// and the two rows are two controls.
fn row_element<T: DesignMapHost>(
    salt: &'static str,
    row: &MapRow,
    cx: &mut Context<T>,
) -> AnyElement {
    let id = row.id;
    let selected = row.selected;
    div()
        .id(SharedString::from(format!("design-map-{salt}-{}", id.0)))
        .debug_selector(move || format!("design-map-{salt}-{}", id.0))
        .flex()
        .flex_col()
        .justify_center()
        .h(px(ROW_H))
        .px(px(6.0))
        .rounded_md()
        .when(selected, |row| {
            row.bg(rgb(theme::tokens_now().selected_row))
        })
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .text_size(px(11.0))
        .text_color(rgb(theme::tokens_now().text))
        .child(div().truncate().child(row.name.clone()))
        .child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::tokens_now().text_secondary))
                .truncate()
                .child(row.detail.clone()),
        )
        .on_click(cx.listener(move |host, _event, _window, cx| {
            host.run_design_map_action(DesignMapAction::Reveal { id }, cx);
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;
    use gpui::{point, size, IntoElement, Render, TestAppContext};
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::rc::Rc;

    // ── A document with components ─────────────────────────────────────────

    /// A component on the page: a frame turned into a component, as the editor
    /// makes one.
    fn component(doc: &mut Document, page: NodeId, name: &str) -> NodeId {
        let id = doc
            .create(page, NodeKind::Frame, name, 0.0, 0.0, 100.0, 100.0)
            .expect("a component");
        doc.get_mut(id).expect("the component").kind = NodeKind::Component {
            description: String::new(),
            props: BTreeMap::new(),
            prop_order: Vec::new(),
        };
        id
    }

    /// Give a component the documentation the map looks for.
    fn document_component(doc: &mut Document, id: NodeId, description: &str, docs_url: &str) {
        let node = doc.get_mut(id).expect("the component");
        node.kind = NodeKind::Component {
            description: description.to_owned(),
            props: BTreeMap::new(),
            prop_order: Vec::new(),
        };
        node.docs_url = if docs_url.is_empty() {
            None
        } else {
            Some(docs_url.to_owned().into())
        };
    }

    /// An instance of `main` inside `parent`: a frame turned into an instance.
    fn instance(doc: &mut Document, parent: NodeId, main: NodeId) -> NodeId {
        let id = doc
            .create(parent, NodeKind::Frame, "Instance", 10.0, 10.0, 40.0, 40.0)
            .expect("an instance");
        doc.get_mut(id).expect("the instance").kind = NodeKind::Instance {
            component: main,
            props: BTreeMap::new(),
        };
        id
    }

    /// A page, a Button, and a Card that places an instance of it.
    fn card_with_a_button() -> (Document, NodeId, NodeId) {
        let mut doc = Document::new("Design system");
        let page = doc.add_page("Page 1");
        let button = component(&mut doc, page, "Button");
        let card = component(&mut doc, page, "Card");
        instance(&mut doc, card, button);
        (doc, card, button)
    }

    /// A component's row from the dependencies list.
    ///
    /// [`DesignMap::row`] answers from the check list first, and an
    /// undocumented component is on both lists, so a test about links has to
    /// say which row it means.
    fn dependency_row(map: &DesignMap, id: NodeId) -> &MapRow {
        map.dependencies
            .iter()
            .find(|row| row.id == id)
            .expect("the component's dependency row")
    }

    // ── The model ──────────────────────────────────────────────────────────

    #[test]
    fn a_component_with_no_description_or_link_is_listed_as_undocumented() {
        let (doc, _card, button) = card_with_a_button();
        let map = DesignMap::read(&doc, &[]);
        let row = map
            .undocumented
            .iter()
            .find(|row| row.id == button)
            .expect("Button is on the check list");
        assert_eq!(row.name, "Button");
        assert_eq!(row.detail, NO_DESCRIPTION_OR_DOCS);
        assert_eq!(
            map.undocumented
                .iter()
                .filter(|row| row.id == button)
                .count(),
            1,
            "a component is named once"
        );
    }

    #[test]
    fn cards_detail_says_it_uses_button() {
        let (doc, card, _button) = card_with_a_button();
        let map = DesignMap::read(&doc, &[]);
        assert_eq!(dependency_row(&map, card).detail, "Uses Button");
    }

    #[test]
    fn buttons_detail_says_card_uses_it() {
        let (doc, _card, button) = card_with_a_button();
        let map = DesignMap::read(&doc, &[]);
        assert_eq!(dependency_row(&map, button).detail, "Used by Card");
    }

    #[test]
    fn the_selection_marks_cards_rows_and_no_others() {
        let (doc, card, button) = card_with_a_button();
        let map = DesignMap::read(&doc, &[card]);
        assert!(
            dependency_row(&map, card).selected,
            "Card's dependency row is selected"
        );
        assert!(
            map.undocumented
                .iter()
                .find(|row| row.id == card)
                .expect("Card's check row")
                .selected,
            "Card's check row is selected too"
        );
        assert!(
            !dependency_row(&map, button).selected,
            "Button's row is not selected"
        );
    }

    #[test]
    fn a_documented_component_empties_the_check_list() {
        let mut doc = Document::new("Design system");
        let page = doc.add_page("Page 1");
        let button = component(&mut doc, page, "Button");
        document_component(
            &mut doc,
            button,
            "A pressable control.",
            "https://example.com/button",
        );
        let map = DesignMap::read(&doc, &[]);
        assert!(
            map.undocumented.is_empty(),
            "nothing is missing documentation"
        );
        assert_eq!(dependency_row(&map, button).detail, NO_LINKS);
    }

    #[test]
    fn what_a_component_lacks_is_named_one_way_or_the_other() {
        let mut doc = Document::new("Design system");
        let page = doc.add_page("Page 1");
        let described = component(&mut doc, page, "Described");
        document_component(&mut doc, described, "Has words.", "");
        let linked = component(&mut doc, page, "Linked");
        document_component(&mut doc, linked, "", "https://example.com");
        let map = DesignMap::read(&doc, &[]);
        assert_eq!(
            map.row(described).expect("a row").detail,
            NO_DOCS_TEXT,
            "a description without a link lacks only the link"
        );
        assert_eq!(
            map.row(linked).expect("a row").detail,
            NO_DESCRIPTION_TEXT,
            "a link without a description lacks only the description"
        );
    }

    #[test]
    fn an_empty_document_has_an_empty_map() {
        let doc = Document::new("Design system");
        let map = DesignMap::read(&doc, &[]);
        assert!(map.is_empty());
        assert!(map.undocumented.is_empty());
        assert!(map.dependencies.is_empty());
    }

    // ── The changes the panel can ask for ──────────────────────────────────

    #[test]
    fn a_reveal_selects_the_component_then_zooms_to_it() {
        let id = NodeId(7);
        let commands = DesignMapAction::Reveal { id }.commands();
        assert_eq!(commands.len(), 2, "the selection, then the zoom");
        assert_eq!(commands[0].0, "select.set", "the selection runs first");
        assert_eq!(commands[0].1, json!({ "ids": [id.0] }));
        assert_eq!(commands[1].0, "view.zoomSelection", "the zoom follows it");
        assert_eq!(commands[1].1, json!({}));
    }

    // ── The panel, in a window ─────────────────────────────────────────────

    /// A host for the section in a window: it draws the map and remembers what
    /// a click asked for.
    struct Host {
        model: DesignMap,
        asked: Rc<RefCell<Vec<DesignMapAction>>>,
    }

    impl DesignMapHost for Host {
        fn run_design_map_action(&mut self, action: DesignMapAction, cx: &mut Context<Self>) {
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
            design_map_section(&self.model, cx)
        }
    }

    /// A selector for an element the section draws, outliving the call.
    fn selector(text: String) -> &'static str {
        Box::leak(text.into_boxed_str())
    }

    #[gpui::test]
    fn the_rows_draw_and_clicking_cards_row_asks_to_reveal_it(cx: &mut TestAppContext) {
        let (doc, card, button) = card_with_a_button();
        let model = DesignMap::read(&doc, &[card]);
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host {
            model,
            asked: Rc::new(RefCell::new(Vec::new())),
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();

        for drawn in [
            format!("design-map-check-{}", button.0),
            format!("design-map-link-{}", card.0),
            format!("design-map-link-{}", button.0),
        ] {
            let drawn = selector(drawn);
            assert!(
                window.debug_bounds(drawn).is_some(),
                "the section draws {drawn}"
            );
        }

        let card_row = window
            .debug_bounds(selector(format!("design-map-link-{}", card.0)))
            .expect("Card's row is on screen");
        window.simulate_click(card_row.center(), gpui::Modifiers::none());
        window.run_until_parked();

        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked, vec![DesignMapAction::Reveal { id: card }]);
    }
}
