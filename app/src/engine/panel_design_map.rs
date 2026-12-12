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
use figcraft_engine::components::{MapEntry, NO_DESCRIPTION, NO_DOCS_URL, dependency_map};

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
