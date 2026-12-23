//! Turning the engine's document into edits against the authored source.
//!
//! # What this module is for
//!
//! Spool's save path is edit-list driven, not document driven:
//! [`crate::project_save::save_project`] takes a list of
//! [`SourceEdit`](crate::project_save::SourceEdit) and writes each one into the
//! smallest authored span that can express it. This module produces that list
//! from the *engine's* document — the one the editor actually draws and edits —
//! so the retired hand-written runtime in `canvas.rs` is no longer the thing
//! that decides what a save writes.
//!
//! ```text
//!   engine document ──this module──> Vec<SourceEdit> ──save_project──> HTML / CSS
//! ```
//!
//! # The identity rule
//!
//! One fact carries the whole module, and it is not re-derived here:
//!
//! > `spool_source::reader::build_node` calls `Node::new(record.node_id(), …)`,
//! > so the engine's [`figcraft_doc::NodeId`] **is** the manifest node id — the
//! > `id:` in `lamine.yaml` — as a `u64`.
//!
//! So the engine's id, the manifest's numeric id, the manifest's `key` (the
//! `data-spool-id` in markup) and the source binding (file plus selector) are
//! four views of one identity:
//!
//! ```text
//!   engine NodeId(7) ──> manifest record id 7 ──> key "spool-frame-hero"
//!                                            └──> binding index.html + selector
//! ```
//!
//! A node the *engine* created has a fresh id above every id the manifest
//! uses, so the manifest has no record for it. Such a node has no source
//! binding — and that used to be the end of it: it was reported as an
//! unsupported edit and nothing was written, which is why drawing a shape
//! left no trace at all.
//!
//! It is not the end of it any more. A node the user drew is new content, and
//! the only honest thing to do with new content is to give it a source
//! binding: mint an identity, author an element for it, and record it in the
//! metadata. That is what [`Plan`] is. The old runtime's rule is kept, aimed
//! the other way: nothing is invented, and a node that cannot be authored —
//! a kind with no HTML spelling, a fill that is not one colour — is reported
//! rather than approximated, while the rest of the document is still written.
//!
//! # The baseline: what the source says
//!
//! The engine's document is compared against the *same project compiled from
//! the authored source*. That baseline is not a snapshot taken when the project
//! was opened: it is recompiled from the bytes on disk at save time, so a save
//! that has already been applied is not applied twice, and a file edited
//! outside the editor is respected.
//!
//! The baseline is compiled by [`spool_source`], the crate that owns the
//! `lamine.yaml` schema and the source-to-model compile. That matters for two
//! reasons, and both are about the cascade:
//!
//! - The reader resolves a declaration per computed longhand, so a
//!   `background` shorthand and a `background-color` declaration compete with
//!   each other and only one of them survives. A property that is *not*
//!   authored for a node is reported as unresolved for it, which is what tells
//!   this module "the source does not own this value" — the difference
//!   between rewriting a declaration and writing a local one.
//! - The reader ranks across stylesheets by specificity first and link order
//!   second, exactly as a browser does. The writer in
//!   [`crate::project_save`] resolves the *same* question with the same
//!   answer, so the declaration an edit rewrites is the one the editor is
//!   drawing.
//!
//! # Which CSS parser the write path uses
//!
//! The write path reads the cascade with [`spool_source::css::Stylesheet`],
//! the same reader the source-to-model compile uses, and so does the engine
//! that draws the document. There is no second reader:
//!
//! | | the app's own reader (gone) | [`spool_source::css::Stylesheet`] |
//! |---|---|---|
//! | used by | the app's renderer (`visual.rs`) and the writer (`project_save.rs`) | the source-to-model compile (`spool-source`) and the writer |
//! | winning declaration | private `winner()`; the writer re-implemented the shorthand grouping in `ownership_spellings` | public `winner()` — the declaration *and* the spelling it was authored as |
//! | `!important` | re-derived from the value text | recorded on the declaration when it is parsed |
//! | selector subset | a type selector may only lead | a type selector may appear anywhere, as CSS allows |
//!
//! **The `spool-source` reader is the better basis for the write path**, for
//! reasons that are not stylistic:
//!
//! 1. It is the reader the document was compiled with. The value the engine
//!    draws and the declaration an edit rewrites then come from one cascade
//!    rather than two that have to agree.
//! 2. It records `!important` as a fact on the declaration. The app's reader
//!    kept the flag inside the value text, so a value that goes through
//!    `var()` substitution could no longer be recognised as important — and
//!    dropping the flag while rewriting a value changes which declaration
//!    wins.
//! 3. It exposes the winning declaration itself, so the writer can ask for
//!    the property *as it was authored* instead of guessing a spelling.
//!
//! The writer switched to it, and the cross-stylesheet ranking — the one place
//! that decides which sheet owns a property — moved with it into
//! [`crate::cascade`], which is the single implementation the writer and the
//! renderer now share.
//!
//! # What is compared
//!
//! | Engine | Authored property |
//! |---|---|
//! | `node.fills` | `background-color` |
//! | `node.strokes` + `node.stroke.weight` | `border` |
//! | `node.corners.radii` | `border-radius` |
//! | `node.opacity` | `opacity` |
//! | text `style.font_size` | `font-size` |
//! | text `style.fills` | `color` |
//! | text `characters` | the element's own text |
//! | `node.width` / `node.height` | `width` / `height` |
//! | `node.transform` | `left` / `top`, or `transform: translate(…)` |
//! | `node.layout` | `display`, `flex-direction`, `flex-wrap`, `justify-content`, `align-items`, `gap`, `padding-*` |
//!
//! The same set the retired runtime wrote, with one addition: a size or a
//! position the *layout* owns is not compared at all, because the layout
//! computes it and the source never said it. Writing a computed size into the
//! source would pin a box the author never sized.
//!
//! # The auto layout
//!
//! A layout is Owner A, and the source expresses it as a flex container: the
//! spellings [`spool_source::reader`] compiles are the ones written back, so
//! that a save followed by a reopen compiles to the same layout.
//!
//! | Engine | Authored property |
//! |---|---|
//! | the layout's presence | `display: flex` |
//! | `layout.mode` | `flex-direction: row` / `column` |
//! | `layout.wrap` | `flex-wrap: wrap` / `nowrap` |
//! | `layout.main_align` | `justify-content` |
//! | `layout.cross_align` | `align-items` |
//! | `layout.gap` and `layout.cross_gap` | `gap`, or `row-gap` and `column-gap` |
//! | `layout.padding` | `padding` |
//!
//! The two gap axes are named by direction in CSS and by role in the engine,
//! and the two only agree in one direction, so the comparison is made in CSS's
//! terms: a horizontal layout separates its items with `column-gap` and its
//! rows with `row-gap`, and a vertical one is the other way round.
//!
//! A property the source does not state is *added* rather than changed: a
//! frame the editor gave an auto layout has no `display: flex` in the source
//! at all, and without one there is no layout to change.
//!
//! The parts of a layout CSS cannot say — a grid, how the wrapped lines share
//! the free space, the canvas stacking order — belong to `lamine.yaml`, and a
//! change to one of them is reported rather than written.

//! # What is not compared
//!
//! Three cases, each for its own reason:
//!
//! - **A node the engine created.** It is new content rather than a changed
//!   one, so it is not compared: it is *authored*. The plan gives it an
//!   identity, an element and a record in the metadata. A node that cannot
//!   be authored is reported, and every other node in the document is still
//!   written.
//! - **A node whose element the source does not carry**, while the metadata
//!   does describe it. That is a created node — an identity without its
//!   authored half — and it is the one case where the save writes an element
//!   rather than changing one.
//! - **A whole project whose source does not compile.** There is no
//!   trustworthy answer about the values it holds, so nothing is compared; the
//!   nodes it does not back are still authorable, and the reason is said out
//!   loud.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use figcraft_doc::color::{Color, Paint};
use figcraft_doc::{AutoLayout, CrossAlign, Document, LayoutMode, MainAlign, Node, NodeId, Sizing};
use spool_source::drawing::{drawing_around, markup_of};
use spool_source::manifest::{Manifest, ManifestError, NodeRecord};
use spool_source::reader::{self, Read, ReadError};

use crate::engine_project::drop_record;
use crate::project_bundle::{BundleError, ProjectBundle, METADATA_FILE};
use crate::project_save::{
    self, NewElement, Placement, SaveError, SaveOutcome, SourceEdit, UnsupportedEdit,
};
use crate::source_document::{
    LamineStructure, ModelError, NodeId as SourceNodeId, PersistentDocument, SourceBinding,
    StructuralNode,
};

/// How far two lengths may differ and still be the same length.
///
/// A tenth of a pixel. The engine measures in `f64` and the source rounds to
/// two decimals, so an exact comparison would report a difference where there
/// is none and write a size the author never asked for.
const LENGTH_EPSILON: f64 = 0.05;

/// How far two opacities may differ and still be the same opacity.
///
/// A thousandth. The engine keeps opacity in `f32` and the source rounds to
/// two decimals, so the same reasoning as [`LENGTH_EPSILON`] applies.
const OPACITY_EPSILON: f64 = 0.001;

/// The changes the engine's document asks for in the authored source.
#[derive(Clone, Debug, Default)]
pub struct EngineSourceEdits {
    /// The edits, in the order they were produced.
    pub edits: Vec<SourceEdit>,
    /// The changes that could not be written, with the reason.
    pub unsupported: Vec<UnsupportedEdit>,
    /// What could not be done at all, beyond the per-node edits.
    ///
    /// A project-level fact — a source that did not compile, a metadata format
    /// this editor does not write — belongs here rather than in
    /// [`Self::unsupported`], which is about nodes.
    pub notes: Vec<String>,
}

/// Why the edits could not be produced at all.
#[derive(Debug)]
pub enum EditError {
    /// The project could not be read.
    Project(BundleError),
    /// `lamine.yaml` is not a manifest this editor can read.
    Manifest {
        /// The metadata file.
        path: PathBuf,
        /// What the manifest reader said.
        source: ManifestError,
    },
}

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Project(error) => write!(f, "the project could not be read: {error}"),
            Self::Manifest { path, source } => write!(
                f,
                "{} is not a manifest this editor can read: {source}",
                path.display()
            ),
        }
    }
}

impl std::error::Error for EditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Project(error) => Some(error),
            Self::Manifest { source, .. } => Some(source),
        }
    }
}

impl From<EditError> for BundleError {
    fn from(error: EditError) -> Self {
        match error {
            EditError::Project(error) => error,
            EditError::Manifest { path, source } => BundleError::MalformedMetadata {
                path,
                source: ModelError::InvalidYaml(source.to_string()),
            },
        }
    }
}

/// The project the engine's document belongs to, as it stands on disk.
#[derive(Clone, Debug)]
pub struct SourceProject {
    /// The manifest: the identity authority.
    ///
    /// Read with [`spool_source::manifest::Manifest`], the crate that defines
    /// the schema, so a version 2 file is read as the version 2 file it is.
    pub manifest: Manifest,
    /// The authored files, project-root-relative path to contents.
    pub sources: BTreeMap<String, String>,
    /// The editor's own model of the project.
    pub document: PersistentDocument,
}

/// Read the project the engine's document belongs to.
///
/// Everything is read once, from disk: the metadata through the crate that
/// defines it, and the authored files through the bundle that already resolves
/// every binding to exactly one element.
pub fn read_project(root: &Path) -> Result<SourceProject, EditError> {
    let bundle = ProjectBundle::load(root).map_err(EditError::Project)?;
    let metadata = bundle.manifest_yaml().ok_or_else(|| {
        EditError::Project(BundleError::MissingMetadata {
            root: root.to_path_buf(),
        })
    })?;
    let manifest = Manifest::from_yaml(metadata).map_err(|source| EditError::Manifest {
        path: root.join(METADATA_FILE),
        source,
    })?;
    let sources = bundle
        .document
        .sources
        .iter()
        .map(|(path, contents)| (path.clone(), contents.clone()))
        .collect();
    Ok(SourceProject {
        manifest,
        sources,
        document: bundle.document,
    })
}

/// The edits that write `live` back to the project in `root`.
///
/// The whole save in one call: read the project, work out what changed, and
/// write it. Returns what was written and what could not be written, so a
/// caller never has to guess whether an edit survived.
pub fn save_engine_document(root: &Path, live: &Document) -> Result<SaveOutcome, SaveError> {
    let project = read_project(root).map_err(|error| SaveError::from(BundleError::from(error)))?;
    // A document that was never compiled has no trustworthy answer about the
    // project, and writing one would empty the metadata. Nothing is written.
    if live.pages.is_empty() {
        return Ok(SaveOutcome {
            written: Vec::new(),
            unsupported: Vec::new(),
            notes: vec![
                "the engine's document holds no page, so it was never compiled from this \
                 project and nothing was written"
                    .to_owned(),
            ],
        });
    }
    let baseline = compile_baseline(&project.manifest, &project.sources);
    let plan = Plan::new(live, &project);
    let mut edits = edits_with(live, &project, &baseline, &plan);
    let document = plan.persistent_document(&project);
    // The metadata the project should hold: the authored manifest with the
    // editor's identity and hierarchy laid over it.
    let manifest = plan.manifest(live, &project, &removed_ids(&baseline, live));
    let mut outcome =
        project_save::save_project_with(root, &document, &edits.edits, Some(&manifest))?;
    outcome.unsupported.append(&mut edits.unsupported);
    outcome.notes.append(&mut edits.notes);
    Ok(outcome)
}

/// The edits that turn the authored source into the engine's document.
///
/// `live` is the engine's document as the user has it; `project` is the
/// project it belongs to, read from disk.
pub fn edits(live: &Document, project: &SourceProject) -> EngineSourceEdits {
    let baseline = compile_baseline(&project.manifest, &project.sources);
    let plan = Plan::new(live, project);
    edits_with(live, project, &baseline, &plan)
}

/// The edits, given the baseline the comparison is made against and the plan
/// that says what to do with the nodes the editor made.
fn edits_with(
    live: &Document,
    project: &SourceProject,
    baseline: &Baseline,
    plan: &Plan,
) -> EngineSourceEdits {
    let mut out = EngineSourceEdits::default();

    // A document that was never compiled has nothing to compare against, and
    // every node the manifest names would look like a node that left the
    // document. Reporting that as a removal would delete the project.
    if live.pages.is_empty() {
        out.notes.push(
            "the engine's document holds no page, so it was never compiled from this \
             project and nothing was written"
                .to_owned(),
        );
        return out;
    }

    match baseline {
        Baseline::Compiled(read) => {
            let mut comparison = Comparison {
                live,
                base: &read.document,
                read: Some(read),
                project,
                out: &mut out,
            };

            for record in &project.manifest.nodes {
                let id = NodeId(record.id);
                let Some(live_node) = live.node(id) else {
                    // The node was in the project and is no longer in the document: it
                    // has to leave the source too, or a reopen brings it back.
                    //
                    // Only if the source still has it. A node the *compile* would not
                    // accept is in neither document, and taking its element out would
                    // delete a layer the editor never had.
                    if read.document.node(id).is_some() {
                        comparison.removed(record);
                    } else {
                        comparison.report(
                            record,
                            "node",
                            "the engine's model would not accept this node, so it is in neither \
                             document and its element was left alone",
                        );
                    }
                    continue;
                };
                comparison.compared(record, live_node);
            }
        }
        Baseline::Broken { unbound, reason } => {
            // The source does not compile, so there is no trustworthy answer
            // about the values it holds and nothing is compared. The nodes it
            // does not back are still authorable: they have an identity in the
            // metadata and no element, which is exactly what a created node
            // is.
            out.notes.push(format!(
                "the authored source did not compile, so only the nodes it does not back \
                 were considered: {reason}"
            ));
            let mut comparison = Comparison {
                live,
                base: live,
                read: None,
                project,
                out: &mut out,
            };
            for record in &project.manifest.nodes {
                if !unbound.contains(&record.id) {
                    continue;
                }
                let Some(live_node) = live.node(NodeId(record.id)) else {
                    continue;
                };
                comparison.created(record, live_node);
            }
        }
    }

    // The nodes the editor made are new content, and new content is authored
    // rather than reported: each one gets an identity, an element and a
    // record in the metadata.
    out.edits.extend(plan.creates());

    // A node that cannot be authored is reported, and the rest of the
    // document is still written. One shape the editor cannot express is one
    // shape that does not open, not a project that does not open.
    for (label, reason) in &plan.refused {
        let Ok(node) = SourceNodeId::new(label.clone()) else {
            continue;
        };
        out.unsupported.push(UnsupportedEdit {
            node,
            kind: "object",
            reason: reason.clone(),
        });
    }

    out
}

/// What the authored source says about the project.
enum Baseline {
    /// The source compiled: every node has an answer, and the answers are
    /// trustworthy.
    ///
    /// Boxed because the compile is a whole document and the other variant is
    /// two small fields.
    Compiled(Box<Read>),
    /// The source did not compile.
    ///
    /// The nodes whose binding does not resolve are still known, and they are
    /// the ones that can be authored: they have an identity in the metadata
    /// and no element. Nothing else is compared, because a baseline built from
    /// a project that does not compile is not a trustworthy answer about the
    /// values the source holds.
    Broken {
        /// The manifest ids the source does not back.
        unbound: Vec<u64>,
        /// Why the source did not compile.
        reason: String,
    },
}

/// Compile the authored source, tolerating a node the source does not back.
///
/// A binding that does not resolve to exactly one element is a node the
/// source does not describe. Dropping it and retrying finds the others, so
/// one stale binding does not stop the rest of the project from being
/// written.
fn compile_baseline(manifest: &Manifest, sources: &BTreeMap<String, String>) -> Baseline {
    match reader::read_with_diagnostics(manifest, sources) {
        Ok(read) => Baseline::Compiled(Box::new(read)),
        Err(error) => {
            let reason = error.to_string();
            let mut working = manifest.clone();
            let mut unbound = Vec::new();
            loop {
                match reader::read_with_diagnostics(&working, sources) {
                    Ok(_) => break,
                    Err(ReadError::UnresolvedBinding { id, .. })
                    | Err(ReadError::AmbiguousBinding { id, .. }) => {
                        if !drop_record(&mut working, id) {
                            break;
                        }
                        unbound.push(id);
                    }
                    Err(_) => break,
                }
            }
            Baseline::Broken { unbound, reason }
        }
    }
}

/// The persistent document the engine's document describes.
///
/// The engine's document is the truth about what the project contains, so the
/// structure projected here is the engine's hierarchy, with the identity and
/// the source binding each node keeps from the manifest.
///
/// The order is the manifest's, and the kind is the manifest's: both are
/// spelled by the metadata, and reproducing them exactly is what lets a save
/// notice that nothing structural changed and leave `lamine.yaml` alone.
/// The nodes the editor made come after them, because they are new.
pub fn persistent_document(live: &Document, project: &SourceProject) -> PersistentDocument {
    Plan::new(live, project).persistent_document(project)
}

/// The editor's node id for a manifest record: the authored key.
fn source_id(record: &NodeRecord) -> Option<SourceNodeId> {
    SourceNodeId::new(record.key.clone()).ok()
}

// ---------------------------------------------------------------------------
// The plan: what a save does with the nodes the editor made
// ---------------------------------------------------------------------------

/// A node of the editor's document, as the save will write it.
///
/// One entry per node, holding everything the three things a save writes
/// need: the edits that author the element, the structure the editor's own
/// model holds, and the record the metadata carries. One source for all
/// three, so they cannot disagree about a node's identity.
#[derive(Clone, Debug)]
struct Planned {
    /// The engine's node.
    id: NodeId,
    /// The authored identity: the `data-spool-id` the element carries.
    key: SourceNodeId,
    /// The layer name. Unique in the project, as the metadata requires.
    name: String,
    /// The manifest's kind.
    kind: String,
    /// The engine's parent. `None` for a node on the page.
    parent: Option<NodeId>,
    /// The engine's children, in paint order.
    children: Vec<NodeId>,
    /// The file the node's element lives in.
    file: String,
    /// The element to author. `None` for a node the source already describes.
    element: Option<NewElement>,
    /// The stroke facts CSS cannot say, for a node the editor made.
    stroke: Option<figcraft_doc::StrokeProps>,
    /// The corner smoothing, which CSS cannot say.
    corners: Option<figcraft_doc::Corners>,
    /// The parts of its auto layout CSS cannot say, for a node the editor made.
    layout: Option<AutoLayout>,
    /// Its sizing in its parent's, when it fills it.
    child_layout: Option<figcraft_doc::ChildLayout>,
}

/// What a save will do with the editor's document.
///
/// The plan is where a node the user drew stops being a problem. It is given
/// an identity, an element and a place in the hierarchy, and the three
/// things a save writes are all projections of it.
#[derive(Clone, Debug, Default)]
struct Plan {
    /// One entry per node: the ones the source describes first, in the
    /// order the metadata lists them, and then the ones the editor made.
    nodes: Vec<Planned>,
    /// The nodes that cannot be authored, with the reason.
    refused: Vec<(String, String)>,
}

impl Plan {
    /// The plan for a document the editor has been working on.
    fn new(live: &Document, project: &SourceProject) -> Plan {
        let mut plan = Plan::default();
        // A document that was never compiled holds nothing to plan, and
        // planning it would empty the project.
        let Some(page) = live.current_page else {
            return plan;
        };
        // The names, made unique: the metadata requires them to be, and a
        // project with two layers called "Rectangle" does not open.
        let names = unique_names(live, project, page);
        // The identities already in use, so a minted one cannot collide.
        let mut keys: BTreeSet<String> = project
            .manifest
            .nodes
            .iter()
            .map(|record| record.key.clone())
            .collect();
        // The nodes the editor made.
        let mut drawn: Vec<Planned> = Vec::new();
        let mut refused: BTreeSet<NodeId> = BTreeSet::new();
        for id in live.subtree(page) {
            let Some(node) = live.node(id) else {
                continue;
            };
            if matches!(node.kind, figcraft_doc::NodeKind::Page { .. }) {
                continue;
            }
            if project.manifest.node(id).is_some() {
                continue;
            }
            // A shape in a drawing: the drawing's own markup has it.
            if drawing_around(live, id).is_some() {
                continue;
            }
            if refused.contains(&id) {
                // Its parent could not be authored, so it cannot be either:
                // there is no element for it to live in.
                plan.refused.push((
                    format!("engine-{}", id.0),
                    "its parent could not be authored, so it has nowhere to be written".to_owned(),
                ));
                continue;
            }
            match plan_drawn(live, project, id, node, &names, &mut keys) {
                Ok(planned) => drawn.push(planned),
                Err(reason) => {
                    refused.insert(id);
                    plan.refused.push((format!("engine-{}", id.0), reason));
                }
            }
        }
        // The nodes the source describes, in the order the metadata lists
        // them: an untouched project has to project onto itself.
        for record in &project.manifest.nodes {
            let id = NodeId(record.id);
            let Some(node) = live.node(id) else {
                continue;
            };
            let Some(key) = source_id(record) else {
                continue;
            };
            plan.nodes.push(Planned {
                id,
                key,
                name: names
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| record.name.clone()),
                kind: record.kind.clone(),
                parent: node.parent,
                children: node.children.clone(),
                file: record.binding.file.clone(),
                element: None,
                stroke: None,
                corners: None,
                layout: None,
                child_layout: None,
            });
        }
        plan.nodes.extend(drawn);
        // The hierarchy the metadata states is the one the plan can describe:
        // a node that could not be authored is not in the metadata, and a
        // parent that named it would be a manifest that does not validate.
        let known: BTreeSet<NodeId> = plan.nodes.iter().map(|planned| planned.id).collect();
        for planned in &mut plan.nodes {
            planned.parent = planned.parent.filter(|parent| known.contains(parent));
            planned.children.retain(|child| known.contains(child));
        }
        plan
    }

    /// The edits that author the elements of the nodes the editor made.
    fn creates(&self) -> Vec<SourceEdit> {
        self.nodes
            .iter()
            .filter_map(|planned| {
                planned.element.as_ref().map(|element| SourceEdit::Create {
                    node: planned.key.clone(),
                    element: element.clone(),
                })
            })
            .collect()
    }

    /// The editor's model of the project, as the save writes it.
    fn persistent_document(&self, project: &SourceProject) -> PersistentDocument {
        let keys: BTreeMap<NodeId, &SourceNodeId> = self
            .nodes
            .iter()
            .map(|planned| (planned.id, &planned.key))
            .collect();
        let nodes = self
            .nodes
            .iter()
            .map(|planned| StructuralNode {
                id: planned.key.clone(),
                name: planned.name.clone(),
                kind: planned.kind.clone(),
                parent: planned
                    .parent
                    .and_then(|parent| keys.get(&parent))
                    .map(|key| (*key).clone()),
                children: planned
                    .children
                    .iter()
                    .filter_map(|child| keys.get(child))
                    .map(|key| (*key).clone())
                    .collect(),
                source: SourceBinding {
                    file: planned.file.clone(),
                    selector: selector_for(&planned.key),
                },
            })
            .collect();
        PersistentDocument {
            structure: LamineStructure { nodes },
            sources: project.document.sources.clone(),
        }
    }

    /// The manifest the project should hold after the save.
    ///
    /// The authored manifest with the editor's identity and hierarchy laid
    /// over it: every Owner B value the author wrote survives, and the nodes
    /// the editor made get records of their own. A record whose node the
    /// editor deleted goes, because the element it describes goes with it.
    ///
    /// The model id is the engine's own: the engine's node id *is* the
    /// manifest's id, so a node the editor made keeps the identity it has
    /// everywhere else, and the next comparison finds it where it left it.
    fn manifest(
        &self,
        live: &Document,
        project: &SourceProject,
        removed: &BTreeSet<u64>,
    ) -> Manifest {
        let mut manifest = project.manifest.clone();
        // A document that was never compiled says nothing about the project,
        // and merging it would empty the metadata.
        if live.current_page.is_none() {
            return manifest;
        }
        manifest
            .nodes
            .retain(|record| !removed.contains(&record.id));
        for planned in &self.nodes {
            if live.node(planned.id).is_none() {
                continue;
            }
            // A node on the page has no parent in the metadata: the page is
            // not a managed node, and the manifest's `parent: None` is what
            // says so.
            let parent = planned
                .parent
                .filter(|parent| Some(*parent) != live.current_page)
                .map(|parent| parent.0);
            let children: Vec<u64> = planned.children.iter().map(|child| child.0).collect();
            match manifest
                .nodes
                .iter_mut()
                .find(|record| record.id == planned.id.0)
            {
                Some(record) => {
                    record.key = planned.key.as_str().to_owned();
                    record.name = planned.name.clone();
                    record.parent = parent;
                    record.children = children;
                    // The binding stays as the author wrote it: the file and
                    // the selector of a node the source describes do not
                    // change, and the kind stays the author's too.
                }
                None => {
                    manifest.nodes.push(NodeRecord {
                        id: planned.id.0,
                        key: planned.key.as_str().to_owned(),
                        name: planned.name.clone(),
                        kind: planned.kind.clone(),
                        parent,
                        children,
                        binding: spool_source::manifest::SourceBinding {
                            file: planned.file.clone(),
                            selector: selector_for(&planned.key),
                        },
                        stroke: planned.stroke.clone(),
                        corners: planned.corners,
                        layout: planned.layout.clone(),
                        child_layout: planned.child_layout.clone(),
                        ..NodeRecord::default()
                    });
                }
            }
        }
        // The document's variables are Spool-specific facts: they persist in the
        // metadata file, never in the authored HTML/CSS.
        manifest.set_variables_document(&live.variables);
        manifest
    }
}

/// The selector that finds a node's element.
fn selector_for(key: &SourceNodeId) -> String {
    format!("[data-spool-id=\"{}\"]", key.as_str())
}

/// The identity and the element for a node the editor made.
fn plan_drawn(
    live: &Document,
    project: &SourceProject,
    id: NodeId,
    node: &Node,
    names: &BTreeMap<NodeId, String>,
    keys: &mut BTreeSet<String>,
) -> Result<Planned, String> {
    let kind = kind_for(node).ok_or_else(|| {
        format!(
            "a {} has no authored spelling this editor can write yet",
            node.kind.type_name().to_lowercase()
        )
    })?;
    let key = mint_key(id, keys)?;
    let file = file_for(live, project, id)?;
    let element = element_for(live, node)?;
    Ok(Planned {
        id,
        key,
        name: names.get(&id).cloned().unwrap_or_else(|| node.name.clone()),
        kind: kind.to_owned(),
        parent: node.parent,
        children: node.children.clone(),
        file,
        element: Some(element),
        stroke: stroke_facts(node),
        corners: corners_facts(node),
        layout: layout_facts(node),
        child_layout: sizing_facts(node),
    })
}

/// The stroke facts CSS cannot say.
///
/// The weight and the colour are the CSS's — they are the `border`
/// declaration — so this record carries only the rest: where the stroke
/// sits, how it ends, how it varies. The weight is left at zero, because
/// the reader takes it from the border, and a value the CSS already owns
/// must not be written here as well.
fn stroke_facts(node: &Node) -> Option<figcraft_doc::StrokeProps> {
    if node.strokes.is_empty() {
        return None;
    }
    let default = figcraft_doc::StrokeProps::default();
    let mut facts = node.stroke.clone();
    facts.weight = 0.0;
    let mut comparable = facts.clone();
    comparable.weight = default.weight;
    if comparable == default {
        None
    } else {
        Some(facts)
    }
}

/// The corner smoothing, which CSS cannot say.
///
/// The radii are the CSS's — they are the `border-radius` declaration — so
/// this record carries only the smoothing, with the radii left at zero.
fn corners_facts(node: &Node) -> Option<figcraft_doc::Corners> {
    if node.corners.smoothing == 0.0 {
        return None;
    }
    Some(figcraft_doc::Corners {
        radii: [0.0; 4],
        smoothing: node.corners.smoothing,
        // The radii are CSS's and only the smoothing is this record's. The corner style has no
        // source representation yet (`corner-shape` is not read), so it stays the default.
        style: figcraft_geom::CornerStyle::default(),
    })
}

/// The manifest's kind for a node, when the reader can compile it.
///
/// The kinds are the ones `spool-source`'s reader knows how to build. A kind
/// it cannot build — a vector, a slice, a boolean operation — is refused
/// rather than written as something else: a manifest that names a kind the
/// reader does not have is a project that does not open.
fn kind_for(node: &Node) -> Option<&'static str> {
    Some(match &node.kind {
        figcraft_doc::NodeKind::Frame => "frame",
        figcraft_doc::NodeKind::Group => "group",
        figcraft_doc::NodeKind::Section { .. } => "section",
        figcraft_doc::NodeKind::Rectangle => "rectangle",
        figcraft_doc::NodeKind::Ellipse { .. } => "ellipse",
        figcraft_doc::NodeKind::Polygon { .. } => "polygon",
        figcraft_doc::NodeKind::Star { .. } => "star",
        figcraft_doc::NodeKind::Line => "line",
        figcraft_doc::NodeKind::Text(_) => "text",
        figcraft_doc::NodeKind::Component { .. } => "component",
        figcraft_doc::NodeKind::ComponentSet { .. } => "componentset",
        figcraft_doc::NodeKind::Instance { .. } => "instance",
        _ => return None,
    })
}

/// The identity a node the editor made is written under.
///
/// The engine's own id, which is opaque and never reused: "spool-node-17".
/// An identity already in use is stepped past, so a minted one can never
/// collide with one the author wrote.
fn mint_key(id: NodeId, taken: &mut BTreeSet<String>) -> Result<SourceNodeId, String> {
    let mut candidate = format!("spool-node-{}", id.0);
    let mut suffix = 2;
    while !taken.insert(candidate.clone()) {
        candidate = format!("spool-node-{}-{suffix}", id.0);
        suffix += 1;
    }
    SourceNodeId::new(candidate)
        .map_err(|error| format!("the identity minted for a new node is not a legal one: {error}"))
}

/// The file a new node's element goes in.
///
/// The file of the nearest ancestor the source describes: a new element
/// belongs beside the elements it is a child of, in the same file. A node on
/// the page has no such ancestor, so it goes in the project's first markup
/// file — where every other page-level element is.
fn file_for(live: &Document, project: &SourceProject, id: NodeId) -> Result<String, String> {
    let mut cursor = live.node(id).and_then(|node| node.parent);
    while let Some(parent) = cursor {
        if let Some(record) = project.manifest.node(parent) {
            return Ok(record.binding.file.clone());
        }
        cursor = live.node(parent).and_then(|node| node.parent);
    }
    primary_markup_file(project)
        .ok_or_else(|| "the project has no markup file to author the element in".to_owned())
}

/// The project's first markup file, in a stable order.
fn primary_markup_file(project: &SourceProject) -> Option<String> {
    let mut files: Vec<&String> = project
        .document
        .sources
        .keys()
        .filter(|file| crate::source_binding::is_markup(file))
        .collect();
    files.sort();
    files.first().map(|file| (*file).clone())
}

/// The layer names the save writes, one per node.
///
/// The editor's names are the truth, but the metadata requires them to be
/// unique: a project with two layers called "Rectangle" does not open. So a
/// name that is already taken gets a number, the way the engine names a new
/// frame.
///
/// The nodes the source describes keep their names as far as they can: those
/// are the ones the author chose, and only a name that is already taken is
/// changed.
fn unique_names(
    live: &Document,
    project: &SourceProject,
    page: NodeId,
) -> BTreeMap<NodeId, String> {
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut out = BTreeMap::new();
    for record in &project.manifest.nodes {
        let id = NodeId(record.id);
        let Some(node) = live.node(id) else {
            continue;
        };
        let name = if node.name.trim().is_empty() {
            record.name.clone()
        } else {
            node.name.clone()
        };
        out.insert(id, take_name(&name, &mut taken));
    }
    for id in live.subtree(page) {
        if out.contains_key(&id) {
            continue;
        }
        let Some(node) = live.node(id) else {
            continue;
        };
        if matches!(node.kind, figcraft_doc::NodeKind::Page { .. })
            || drawing_around(live, id).is_some()
        {
            continue;
        }
        out.insert(id, take_name(&node.name, &mut taken));
    }
    out
}

/// A name no other layer has.
fn take_name(name: &str, taken: &mut BTreeSet<String>) -> String {
    let base = if name.trim().is_empty() {
        "Layer"
    } else {
        name
    };
    let mut candidate = base.to_owned();
    let mut suffix = 2;
    while !taken.insert(candidate.clone()) {
        candidate = format!("{base} {suffix}");
        suffix += 1;
    }
    candidate
}

/// The element to author for a node the editor made.
///
/// The geometry and the paint are Owner A: they are authored in the
/// element's own `style`, the way the retired runtime authored a created
/// box. The identity and the hierarchy are Owner B and live in the
/// metadata, not here.
fn element_for(live: &Document, node: &Node) -> Result<NewElement, String> {
    let mut declarations: Vec<(String, String)> = Vec::new();

    // The place. A node the layout positions has no authored position: the
    // layout computes it, and writing one would pin a box the layout owns.
    if !position_is_layout_owned(live, node) {
        let at = figcraft_geom::translation(node.transform);
        declarations.push(("position".to_owned(), "absolute".to_owned()));
        declarations.push((
            "left".to_owned(),
            format!("{}px", project_save::css_length(at.x as f32)),
        ));
        declarations.push((
            "top".to_owned(),
            format!("{}px", project_save::css_length(at.y as f32)),
        ));
    }
    // The size, for the same reason: only the sides the layout does not work out.
    for (property, sizing, length) in [
        ("width", node.child_layout.sizing_h, node.width),
        ("height", node.child_layout.sizing_v, node.height),
    ] {
        if sizing == Sizing::Fixed {
            let length = project_save::css_length(length as f32);
            declarations.push((property.to_owned(), format!("{length}px")));
        }
    }
    let limits = [
        ("min-width", node.child_layout.min_w),
        ("max-width", node.child_layout.max_w),
        ("min-height", node.child_layout.min_h),
        ("max-height", node.child_layout.max_h),
    ];
    for (property, limit) in limits {
        if let Some(limit) = limit {
            declarations.push((property.to_owned(), css_px(limit)));
        }
    }
    // How it arranges what is in it. A grid is the metadata's.
    let layout = node.layout.as_ref();
    if let Some(layout) = layout.filter(|layout| layout.mode != LayoutMode::Grid) {
        let unstated = reader::unstated_layout();
        let mut say = |property: &str, value: &str| {
            declarations.push((property.to_owned(), value.to_owned()));
        };
        say("display", "flex");
        let vertical = layout.mode == LayoutMode::Vertical;
        say("flex-direction", if vertical { "column" } else { "row" });
        if layout.wrap {
            say("flex-wrap", "wrap");
        }
        let (column, row) = css_gaps(layout);
        if column == row {
            say("gap", &css_px(column));
        } else {
            say("column-gap", &css_px(column));
            say("row-gap", &css_px(row));
        }
        if layout.padding != unstated.padding {
            say("padding", &padding_value(layout.padding));
        }
        say("justify-content", main_align_keyword(layout.main_align));
        say("align-items", cross_align_keyword(layout.cross_align));
    }
    // The fill.
    if node.fills.len() > 1 {
        return Err(
            "a node with more than one fill has no CSS spelling this editor can write yet"
                .to_owned(),
        );
    }
    // A text's fill is its colour, below.
    let boxed = node.kind.text().is_none();
    if let Some(paint) = node.fills.first().filter(|_| boxed) {
        let Some(color) = solid(Some(paint)) else {
            return Err(
                "a fill that is not one solid colour has no CSS spelling this editor can write \
                 yet"
                .to_owned(),
            );
        };
        declarations.push(("background-color".to_owned(), css_color(color)));
    }
    // The stroke. The weight and the colour are the CSS's; the alignment and
    // the caps are the metadata's, and the plan carries them there.
    if node.strokes.len() > 1 {
        return Err(
            "a node with more than one stroke has no CSS spelling this editor can write yet"
                .to_owned(),
        );
    }
    if let Some(paint) = node.strokes.first() {
        let Some(color) = solid(Some(paint)) else {
            return Err(
                "a stroke that is not one solid colour has no CSS spelling this editor can \
                 write yet"
                    .to_owned(),
            );
        };
        declarations.push((
            "border".to_owned(),
            format!(
                "{}px solid {}",
                project_save::css_length(node.stroke.weight as f32),
                css_color(color)
            ),
        ));
    }
    // The corner radii.
    if node.corners.radii != [0.0; 4] {
        declarations.push(("border-radius".to_owned(), radii_value(node.corners.radii)));
    }
    // The opacity.
    if (node.opacity as f64 - 1.0).abs() > OPACITY_EPSILON {
        declarations.push(("opacity".to_owned(), project_save::css_length(node.opacity)));
    }
    // The text, and the two properties the reader needs to compile it.
    let mut text = None;
    if let Some(data) = node.kind.text() {
        text = Some(data.characters.clone()).filter(|text| !text.is_empty());
        declarations.push((
            "font-size".to_owned(),
            format!(
                "{}px",
                project_save::css_length(data.style.font_size as f32)
            ),
        ));
        if let Some(color) = text_color(data).or_else(|| solid(node.fills.first())) {
            declarations.push(("color".to_owned(), css_color(color)));
        }
        let align = match data.align_h {
            figcraft_doc::TextAlignH::Center => Some("center"),
            figcraft_doc::TextAlignH::Right => Some("right"),
            _ => None,
        };
        if let Some(align) = align {
            declarations.push(("text-align".to_owned(), align.to_owned()));
        }
    }

    Ok(NewElement {
        tag: "div".to_owned(),
        text,
        declarations,
        drawing: markup_of(live, node.id).map(str::to_owned),
    })
}

/// A layout CSS cannot say all of: a grid, or a flex container with facts of the engine's own.
fn layout_facts(node: &Node) -> Option<AutoLayout> {
    let layout = node.layout.as_ref()?;
    let usual = AutoLayout::default();
    let said = layout.mode != LayoutMode::Grid
        && layout.content_align == usual.content_align
        && layout.strokes_included == usual.strokes_included
        && layout.reverse_z == usual.reverse_z;
    (!said).then(|| layout.clone())
}

/// Filling the parent has no CSS here. Hugging needs none: it is having no size.
fn sizing_facts(node: &Node) -> Option<figcraft_doc::ChildLayout> {
    let child = &node.child_layout;
    let fills = child.sizing_h == Sizing::Fill || child.sizing_v == Sizing::Fill;
    fills.then(|| child.clone())
}

/// The records whose nodes the editor deleted.
///
/// A node the editor removed has to leave the metadata as well as the source:
/// a record that names an element which is no longer there is a project that
/// does not open. A node the source does not have is left alone, because its
/// element is still there.
fn removed_ids(baseline: &Baseline, live: &Document) -> BTreeSet<u64> {
    let Baseline::Compiled(read) = baseline else {
        return BTreeSet::new();
    };
    read.document
        .ids()
        .filter(|id| live.node(*id).is_none())
        .map(|id| id.0)
        .collect()
}

/// The comparison of one project, between the engine's document and the
/// source it was compiled from.
struct Comparison<'a> {
    /// The engine's document, as the user has it.
    live: &'a Document,
    /// The same project, compiled from the authored source.
    base: &'a Document,
    /// The compile, with the diagnostics that say what the source did not own.
    ///
    /// `None` when the source did not compile at all: then there is no
    /// baseline, and nothing is compared.
    read: Option<&'a Read>,
    /// The project the engine's document belongs to.
    project: &'a SourceProject,
    /// What the comparison has found so far.
    out: &'a mut EngineSourceEdits,
}

impl Comparison<'_> {
    /// A node that left the document takes its authored element with it.
    fn removed(&mut self, record: &NodeRecord) {
        let Some(id) = source_id(record) else {
            return;
        };
        self.out.edits.push(SourceEdit::Remove {
            node: id,
            file: record.binding.file.clone(),
        });
    }

    /// A node the manifest describes and the editor holds, but whose element
    /// the source does not carry.
    ///
    /// It has an identity — a key, a file and a selector, all in the metadata
    /// — and no authored half. That is what a created node is: the identity
    /// exists, and the element is what the identity has to bind to.
    ///
    /// The element is authored complete, the way the retired runtime authored
    /// one: a created box has no authored position for the flow to discover,
    /// so it is taken out of the flow and given coordinates from where the
    /// editor put it, and it is given the size and the appearance the editor
    /// is showing, so that it looks the same after a reopen.
    fn created(&mut self, record: &NodeRecord, live_node: &Node) {
        let Some(key) = source_id(record) else {
            self.report(
                record,
                "create",
                "its authored key is not a legal node id, so it cannot be addressed in \
                 the source",
            );
            return;
        };
        let at = figcraft_geom::translation(live_node.transform);
        let mut declarations = vec![
            ("position".to_owned(), "absolute".to_owned()),
            (
                "left".to_owned(),
                format!("{}px", project_save::css_length(at.x as f32)),
            ),
            (
                "top".to_owned(),
                format!("{}px", project_save::css_length(at.y as f32)),
            ),
            (
                "width".to_owned(),
                format!("{}px", project_save::css_length(live_node.width as f32)),
            ),
            (
                "height".to_owned(),
                format!("{}px", project_save::css_length(live_node.height as f32)),
            ),
        ];
        if let Some(color) = solid(live_node.fills.first()) {
            declarations.push(("background-color".to_owned(), css_color(color)));
        }
        if live_node.corners.radii != [0.0; 4] {
            declarations.push((
                "border-radius".to_owned(),
                radii_value(live_node.corners.radii),
            ));
        }
        let text = live_node
            .kind
            .text()
            .map(|text| text.characters.clone())
            .filter(|text| !text.is_empty());
        self.out.edits.push(SourceEdit::Create {
            node: key,
            element: NewElement {
                tag: "div".to_owned(),
                text,
                declarations,
                drawing: markup_of(self.live, live_node.id).map(str::to_owned),
            },
        });
    }

    /// Everything that changed about one node.
    fn compared(&mut self, record: &NodeRecord, live_node: &Node) {
        let id = NodeId(record.id);
        let Some(base_node) = self.base.node(id) else {
            self.report(
                record,
                "node",
                "the authored source does not describe this node, so there is nothing to \
                 compare it against",
            );
            return;
        };
        let Some(key) = source_id(record) else {
            self.report(
                record,
                "node",
                "its authored key is not a legal node id, so it cannot be addressed in \
                 the source",
            );
            return;
        };
        self.styles(&key, live_node, base_node);
        self.text(&key, live_node, base_node);
        self.geometry(&key, live_node, base_node);
        self.layout(&key, record, live_node, base_node);
        if markup_of(self.live, id).is_some() && self.redrawn(live_node, base_node) {
            self.report(
                record,
                "drawing",
                "a shape in this drawing was changed, and only the drawing as a whole can be saved \
                 yet",
            );
        }
    }

    /// Whether a shape in a drawing is not as its markup has it. Its pictures are not looked at:
    /// they are not read for a save.
    fn redrawn(&self, live_node: &Node, base_node: &Node) -> bool {
        let shapes = |doc: &Document, id| doc.subtree(id).len();
        if shapes(self.live, live_node.id) != shapes(self.base, base_node.id) {
            return true;
        }
        // A drawing made larger has larger shapes.
        let resized = (live_node.width - base_node.width).abs() > LENGTH_EPSILON
            || (live_node.height - base_node.height).abs() > LENGTH_EPSILON;
        self.base
            .subtree(base_node.id)
            .into_iter()
            .skip(1)
            .any(|id| {
                let (Some(live), Some(base)) = (self.live.node(id), self.base.node(id)) else {
                    return true;
                };
                let words = |node: &Node| node.kind.text().map(|text| text.characters.clone());
                let at = |node: &Node| figcraft_geom::translation(node.transform);
                // The engine places a text by its measure, and a group by what is in it.
                let placed = !resized && live.kind.text().is_none() && live.children.is_empty();
                let moved = (at(live) - at(base)).hypot() > 0.01;
                words(live) != words(base)
                    || solid(live.fills.first()) != solid(base.fills.first())
                    || live.visible != base.visible
                    || (placed && moved)
            })
    }

    /// A change that could not be written, named after the node it is about.
    fn report(&mut self, record: &NodeRecord, kind: &'static str, reason: &str) {
        let node = match source_id(record) {
            Some(node) => node,
            None => {
                self.out.notes.push(format!(
                    "node {} could not be reported: its authored key is not a legal node id",
                    record.id
                ));
                return;
            }
        };
        self.out.unsupported.push(UnsupportedEdit {
            node,
            kind,
            reason: reason.to_owned(),
        });
    }

    /// The appearance that changed, one property at a time.
    ///
    /// Only what actually changed becomes an edit: writing an unchanged fill
    /// back would replace a declaration the author wrote with one the editor
    /// chose, and the two differ in more than their bytes.
    fn styles(&mut self, key: &SourceNodeId, live_node: &Node, base_node: &Node) {
        let live_fill = solid(live_node.fills.first());
        let base_fill = solid(base_node.fills.first());
        if live_fill != base_fill {
            if let Some(color) = live_fill {
                self.style(key, "background-color", &css_color(color));
            }
        }

        let live_stroke = stroke(live_node);
        let base_stroke = stroke(base_node);
        if live_stroke != base_stroke {
            if let Some((weight, color)) = live_stroke {
                self.style(
                    key,
                    "border",
                    &format!(
                        "{}px solid {}",
                        project_save::css_length(weight as f32),
                        css_color(color)
                    ),
                );
            }
        }

        if (live_node.opacity as f64 - base_node.opacity as f64).abs() > OPACITY_EPSILON {
            self.style(key, "opacity", &project_save::css_length(live_node.opacity));
        }

        if live_node.corners.radii != base_node.corners.radii {
            self.style(key, "border-radius", &radii_value(live_node.corners.radii));
        }

        let (Some(live_text), Some(base_text)) = (live_node.kind.text(), base_node.kind.text())
        else {
            return;
        };
        if (live_text.style.font_size - base_text.style.font_size).abs() > LENGTH_EPSILON {
            self.style(
                key,
                "font-size",
                &format!(
                    "{}px",
                    project_save::css_length(live_text.style.font_size as f32)
                ),
            );
        }
        let live_color = text_color(live_text);
        let base_color = text_color(base_text);
        if live_color != base_color {
            if let Some(color) = live_color {
                self.style(key, "color", &css_color(color));
            }
        }
    }

    /// The text that changed.
    fn text(&mut self, key: &SourceNodeId, live_node: &Node, base_node: &Node) {
        let (Some(live_text), Some(base_text)) = (live_node.kind.text(), base_node.kind.text())
        else {
            return;
        };
        if live_text.characters == base_text.characters {
            return;
        }
        // An empty text is not written: the element owns a single run of text
        // or it owns none, and clearing one is a change the source subset
        // cannot express without destroying what the author wrote around it.
        if live_text.characters.is_empty() {
            return;
        }
        self.out.edits.push(SourceEdit::Text {
            node: key.clone(),
            text: live_text.characters.clone(),
        });
    }

    /// The size and the position that changed.
    ///
    /// A position the *layout* owns, or a side it sizes, is not compared at all:
    /// the layout computes it, the source never said it, and writing a computed
    /// value into the source would pin a box the author never sized.
    fn geometry(&mut self, key: &SourceNodeId, live_node: &Node, base_node: &Node) {
        // Not gated on `source_owns`. A size the source never stated has no
        // authored owner, and a write to it becomes a local declaration
        // rather than a change to a shared rule -- which is exactly what
        // `source_owns` says a write should do. Gating on it dropped the
        // resize entirely: the box was drawn, the save said nothing, and
        // the next open had the old size.
        //
        // Each side on its own: a box as tall as its contents still has the
        // width someone gave it.
        let child = &live_node.child_layout;
        let resized = |sizing: Sizing, live: f64, base: f64, min: Option<f64>, max: Option<f64>| {
            // A size its own limits changed was not changed by anyone.
            let base = figcraft_layout::clamp_size(base, min, max);
            let changed = sizing == Sizing::Fixed && (live - base).abs() > LENGTH_EPSILON;
            changed.then_some(live as f32)
        };
        let width = resized(
            child.sizing_h,
            live_node.width,
            base_node.width,
            child.min_w,
            child.max_w,
        );
        let height = resized(
            child.sizing_v,
            live_node.height,
            base_node.height,
            child.min_h,
            child.max_h,
        );

        let mut placement = None;
        if !position_is_layout_owned(self.live, live_node) {
            let live_at = figcraft_geom::translation(live_node.transform);
            let base_at = figcraft_geom::translation(base_node.transform);
            let dx = live_at.x - base_at.x;
            let dy = live_at.y - base_at.y;
            if dx.abs() > LENGTH_EPSILON || dy.abs() > LENGTH_EPSILON {
                placement = Some(self.placement(key, live_at, dx, dy));
            }
        }

        if width.is_none() && height.is_none() && placement.is_none() {
            return;
        }
        self.out.edits.push(SourceEdit::Geometry {
            node: key.clone(),
            placement,
            width,
            height,
        });
    }

    /// How a moved element's new position is expressed in source.
    ///
    /// The two cases have different honest answers, and the writer decides
    /// which one to write: an element already out of the flow is written as
    /// `left`/`top` from its containing block, and one in the flow is written
    /// as a `transform: translate(…)` that composes with what the author
    /// already wrote.
    fn placement(
        &self,
        key: &SourceNodeId,
        live_at: figcraft_geom::Point,
        dx: f64,
        dy: f64,
    ) -> Placement {
        let out_of_flow = self
            .project
            .document
            .structure
            .nodes
            .iter()
            .find(|node| &node.id == key)
            .and_then(|node| project_save::is_out_of_flow(&self.project.document, node).ok())
            .unwrap_or(false);
        if out_of_flow {
            Placement::ContainingBlock {
                x: live_at.x as f32,
                y: live_at.y as f32,
            }
        } else {
            Placement::Flow {
                dx: dx as f32,
                dy: dy as f32,
            }
        }
    }

    /// Whether the source authored `property` for a node that is **not** a flex
    /// container.
    ///
    /// The reader's diagnostics read differently for the two cases, and the
    /// difference matters here. For a flex container an unresolved property is
    /// one the source did *not* author — the engine's own value stands. For a
    /// node that is not one, an unresolved layout property is one the source
    /// *did* author: it had no layout to apply to, so it was reported rather
    /// than dropped. The same list therefore answers two opposite questions,
    /// and which one it answers depends on the node.
    fn source_authored_without_a_layout(&self, id: NodeId, property: &str) -> bool {
        self.read.is_some_and(|read| {
            read.unresolved_for(id)
                .any(|unresolved| unresolved.property == property)
        })
    }

    /// The auto layout that changed.
    ///
    /// A layout is Owner A, and the source expresses it as a flex container.
    /// The spellings written here are the ones
    /// [`spool_source::reader`](spool_source::reader) compiles, so a save
    /// followed by a reopen compiles back to the same layout.
    ///
    /// A property the source does not state is *added* rather than changed: a
    /// frame the editor gave an auto layout has no `display: flex` in the
    /// source at all, and without one there is no layout to change.
    fn layout(
        &mut self,
        key: &SourceNodeId,
        record: &NodeRecord,
        live_node: &Node,
        base_node: &Node,
    ) {
        let live = live_node.layout.as_ref();
        let base = base_node.layout.as_ref();
        // A grid is not a flex container. The CSS has no spelling for one, and
        // the manifest owns it, so nothing is written: a `display: flex` beside
        // a grid would be a second owner saying the opposite.
        if live.is_some_and(|live| live.mode == LayoutMode::Grid)
            || base.is_some_and(|base| base.mode == LayoutMode::Grid)
        {
            if live != base {
                self.report(
                    record,
                    "layout",
                    "a grid auto layout has no CSS spelling; it is authored in \
                     lamine.yaml, which this editor does not rewrite",
                );
            }
            return;
        }
        match (live, base) {
            // Neither document has a layout: nothing to say.
            (None, None) => {}
            // The layout was removed. The source still declares a flex
            // container, so the layout comes back on a reopen, and taking an
            // authored declaration out is not something this writer does.
            (None, Some(_)) => self.report(
                record,
                "layout",
                "the auto layout was removed, but the source still declares a flex \
                 container, and removing an authored declaration is not something this \
                 editor does",
            ),
            // The layout is new to the source: it has to be added, and `display:
            // flex` has to be added with it, because without one the source does
            // not describe a layout at all.
            (Some(live), None) => {
                self.style(key, "display", "flex");
                // What the source will hold once it is a flex container: the
                // manifest's half of the layout, or what CSS gives one that says no more.
                let base = record
                    .layout
                    .clone()
                    .unwrap_or_else(reader::unstated_layout);
                self.layout_properties(record, key, live, &base, true);
            }
            (Some(live), Some(base)) => self.layout_properties(record, key, live, base, false),
        }
    }

    /// The layout's own properties, one at a time.
    ///
    /// `source_has_no_layout` says the source does not declare a flex
    /// container for this node. Then a layout property the source authored
    /// anyway was inert — it had no layout to apply to — and it becomes live
    /// the moment `display: flex` is written. It is written again here, or the
    /// source would end up saying something the editor never asked for.
    fn layout_properties(
        &mut self,
        record: &NodeRecord,
        key: &SourceNodeId,
        live: &AutoLayout,
        base: &AutoLayout,
        source_has_no_layout: bool,
    ) {
        let id = NodeId(record.id);
        // Asked before anything is written, because the question is about the
        // source and the writes are about the document.
        let direction_authored =
            source_has_no_layout && self.source_authored_without_a_layout(id, "flex-direction");
        let wrap_authored =
            source_has_no_layout && self.source_authored_without_a_layout(id, "flex-wrap");
        let main_align_authored =
            source_has_no_layout && self.source_authored_without_a_layout(id, "justify-content");
        let cross_align_authored =
            source_has_no_layout && self.source_authored_without_a_layout(id, "align-items");
        let gap_authored = source_has_no_layout
            && (self.source_authored_without_a_layout(id, "gap")
                || self.source_authored_without_a_layout(id, "row-gap")
                || self.source_authored_without_a_layout(id, "column-gap"));
        let padding_authored = source_has_no_layout
            && (self.source_authored_without_a_layout(id, "padding")
                || self.source_authored_without_a_layout(id, "padding-top")
                || self.source_authored_without_a_layout(id, "padding-right")
                || self.source_authored_without_a_layout(id, "padding-bottom")
                || self.source_authored_without_a_layout(id, "padding-left"));

        // The direction the items flow in.
        if live.mode != base.mode || direction_authored {
            match live.mode {
                LayoutMode::Horizontal => self.style(key, "flex-direction", "row"),
                LayoutMode::Vertical => self.style(key, "flex-direction", "column"),
                // A grid never reaches here: it has no CSS spelling at all, and
                // it is reported rather than written.
                LayoutMode::Grid => {}
            }
        }

        // Whether the lines wrap.
        if live.wrap != base.wrap || wrap_authored {
            self.style(key, "flex-wrap", if live.wrap { "wrap" } else { "nowrap" });
        }

        // The alignment along the main axis.
        if live.main_align != base.main_align || main_align_authored {
            self.style(key, "justify-content", main_align_keyword(live.main_align));
        }

        // The alignment across the main axis.
        if live.cross_align != base.cross_align || cross_align_authored {
            self.style(key, "align-items", cross_align_keyword(live.cross_align));
        }

        // The two gap axes. One value says both of them, so it is written when
        // they agree; when they do not, each axis is written on its own.
        let (live_column, live_row) = css_gaps(live);
        let (base_column, base_row) = css_gaps(base);
        if live_column == live_row {
            if live_column != base_column || live_row != base_row || gap_authored {
                self.style(key, "gap", &css_px(live_column));
            }
        } else {
            if live_column != base_column || gap_authored {
                self.style(key, "column-gap", &css_px(live_column));
            }
            if live_row != base_row || gap_authored {
                self.style(key, "row-gap", &css_px(live_row));
            }
        }

        // The padding. One property with four sides, so one declaration: the
        // shorthand is what the reader compiles, and it is written in the
        // shortest form that says the same four sides.
        if live.padding != base.padding || padding_authored {
            self.style(key, "padding", &padding_value(live.padding));
        }

        self.layout_without_a_css_spelling(record, live, base);
    }

    /// The parts of a layout that CSS cannot say.
    ///
    /// A grid, how the wrapped lines share the free space, the canvas stacking
    /// order: these belong to `lamine.yaml`, and the writer does not rewrite
    /// the metadata's layout. A change to one of them is reported rather than
    /// written, because writing it would put a second owner on the property.
    fn layout_without_a_css_spelling(
        &mut self,
        record: &NodeRecord,
        live: &AutoLayout,
        base: &AutoLayout,
    ) {
        let mut inexpressible: Vec<&str> = Vec::new();
        if live.content_align != base.content_align {
            inexpressible.push("how the wrapped lines share the free space");
        }
        if live.grid_columns != base.grid_columns || live.grid_rows != base.grid_rows {
            inexpressible.push("the grid's column and row counts");
        }
        if live.column_tracks != base.column_tracks || live.row_tracks != base.row_tracks {
            inexpressible.push("the grid's track sizes");
        }
        if live.strokes_included != base.strokes_included {
            inexpressible.push("whether the frame's own strokes take up space");
        }
        if live.reverse_z != base.reverse_z {
            inexpressible.push("the order the children are painted in");
        }
        if inexpressible.is_empty() {
            return;
        }
        self.report(
            record,
            "layout",
            &format!(
                "{} is authored in lamine.yaml, which this editor does not rewrite",
                inexpressible.join(", and ")
            ),
        );
    }

    /// One style edit.
    fn style(&mut self, key: &SourceNodeId, property: &str, value: &str) {
        self.out.edits.push(SourceEdit::Style {
            node: key.clone(),
            property: property.to_owned(),
            value: value.to_owned(),
        });
    }
}

/// Whether the layout, rather than the source, decides a node's place.
fn position_is_layout_owned(live: &Document, node: &Node) -> bool {
    in_auto_layout_flow(live, node)
}

/// Whether the node is placed by an auto-layout frame.
fn in_auto_layout_flow(live: &Document, node: &Node) -> bool {
    if node.child_layout.absolute {
        return false;
    }
    node.parent
        .and_then(|parent| live.node(parent))
        .is_some_and(|parent| parent.layout.is_some() && parent.kind.is_frame_like())
}

/// The solid colour of a paint, if it is one.
fn solid(paint: Option<&Paint>) -> Option<Color> {
    paint.and_then(Paint::solid_color)
}

/// The stroke of a node: its weight and its colour, if it has one.
fn stroke(node: &Node) -> Option<(f64, Color)> {
    solid(node.strokes.first()).map(|color| (node.stroke.weight, color))
}

/// The colour a text node's own style paints with.
fn text_color(text: &figcraft_doc::TextData) -> Option<Color> {
    solid(text.style.fills.as_ref().and_then(|fills| fills.first()))
}

/// A colour as the author would write it.
fn css_color(color: Color) -> String {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
    let rgb = format!(
        "#{:02x}{:02x}{:02x}",
        channel(color.r),
        channel(color.g),
        channel(color.b)
    );
    // AN ALPHA THE SOURCE CAN CARRY.
    //
    // The engine's colour has an alpha and the engine's `fill` carries it, so
    // the picker shows it and writes it back. Writing `#rrggbb` DROPPED it
    // silently: a colour the user could see at 40% went to disk fully opaque.
    //
    // `rgba(r, g, b, a)` is CSS, and Spool's own reader already compiles it --
    // `spool-source`'s `read_color` calls `Color::parse_css` -- so the write
    // path was the only gap.
    if color.a >= 0.999 {
        rgb
    } else {
        format!(
            "rgba({}, {}, {}, {})",
            channel(color.r),
            channel(color.g),
            channel(color.b),
            (color.a.clamp(0.0, 1.0) * 100.0).round() / 100.0
        )
    }
}

/// Corner radii as the author would write them.
fn radii_value(radii: [f64; 4]) -> String {
    let lengths = |value: f64| project_save::css_length(value as f32);
    if radii[0] == radii[1] && radii[1] == radii[2] && radii[2] == radii[3] {
        return format!("{}px", lengths(radii[0]));
    }
    format!(
        "{}px {}px {}px {}px",
        lengths(radii[0]),
        lengths(radii[1]),
        lengths(radii[2]),
        lengths(radii[3])
    )
}

/// The gap of each CSS axis, for a layout in the mode it has.
///
/// CSS names its axes by direction and the engine names them by role, and the
/// two agree in one direction only: a horizontal layout separates its items
/// with `column-gap` and its rows with `row-gap`, and a vertical one is the
/// other way round. The reader compiles it the same way, so this is the one
/// place the two have to agree.
///
/// The first value is the column gap, the second the row gap.
fn css_gaps(layout: &AutoLayout) -> (f64, f64) {
    match layout.mode {
        LayoutMode::Horizontal => (layout.gap, layout.cross_gap),
        _ => (layout.cross_gap, layout.gap),
    }
}

/// `justify-content` for an alignment along the main axis.
fn main_align_keyword(align: MainAlign) -> &'static str {
    match align {
        MainAlign::Min => "flex-start",
        MainAlign::Center => "center",
        MainAlign::Max => "flex-end",
        MainAlign::SpaceBetween => "space-between",
        MainAlign::SpaceAround => "space-around",
        MainAlign::SpaceEvenly => "space-evenly",
    }
}

/// `align-items` for an alignment across the main axis.
fn cross_align_keyword(align: CrossAlign) -> &'static str {
    match align {
        CrossAlign::Min => "flex-start",
        CrossAlign::Center => "center",
        CrossAlign::Max => "flex-end",
        CrossAlign::Baseline => "baseline",
    }
}

/// A length as the author would write it.
fn css_px(value: f64) -> String {
    format!("{}px", project_save::css_length(value as f32))
}

/// The padding as the author would write it.
///
/// The shorthand carries one, two, three or four lengths, and each form means
/// a different set of sides, so the shortest form that says the same four
/// sides is the one written: `padding: 4px` for a uniform padding and
/// `padding: 1px 2px 3px 4px` for a mixed one.
fn padding_value(padding: [f64; 4]) -> String {
    let [top, right, bottom, left] = padding;
    if top == right && right == bottom && bottom == left {
        return css_px(top);
    }
    if top == bottom && right == left {
        return format!("{} {}", css_px(top), css_px(right));
    }
    if right == left {
        return format!("{} {} {}", css_px(top), css_px(right), css_px(bottom));
    }
    format!(
        "{} {} {} {}",
        css_px(top),
        css_px(right),
        css_px(bottom),
        css_px(left)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::color::{Color, Paint};
    use figcraft_doc::NodeKind;

    /// A committed fixture, copied to a scratch directory so it can be written to.
    fn scratch(fixture: &str) -> PathBuf {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fixtures")
            .join(fixture);
        let to = std::env::temp_dir().join(format!(
            "spool-source-edits-{fixture}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&to);
        copy_tree(&from, &to).expect("copy fixture");
        to
    }

    fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            let target = to.join(entry.file_name());
            if entry.file_type()?.is_dir() {
                copy_tree(&entry.path(), &target)?;
            } else {
                std::fs::copy(entry.path(), &target)?;
            }
        }
        Ok(())
    }

    /// The project, and the document the authored source compiles into.
    fn project_and_document(root: &Path) -> (SourceProject, Document) {
        let project = read_project(root).expect("the project reads");
        let read = reader::read_with_diagnostics(&project.manifest, &project.sources)
            .expect("the source compiles");
        (project, read.document)
    }

    /// The engine id of the node with a given authored key.
    fn engine_id(project: &SourceProject, key: &str) -> NodeId {
        project
            .manifest
            .node_by_key(key)
            .expect("the manifest describes the node")
            .node_id()
    }

    /// The style edits for one node, as `(property, value)` pairs.
    fn styles_for(edits: &EngineSourceEdits, key: &str) -> Vec<(String, String)> {
        edits
            .edits
            .iter()
            .filter_map(|edit| match edit {
                SourceEdit::Style {
                    node,
                    property,
                    value,
                } if node.as_str() == key => Some((property.clone(), value.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_engine_id_is_the_manifest_node_id() {
        // The identity rule this module is built on: `spool-source` builds a
        // node with the manifest's own id, so the engine's id and the
        // manifest's id are the same number.
        let root = scratch("cascade");
        let (project, document) = project_and_document(&root);
        let record = project
            .manifest
            .node_by_key("spool-frame-hero")
            .expect("the hero is described");
        assert_eq!(record.id, 1);
        assert!(
            document.node(NodeId(1)).is_some(),
            "the engine's node 1 is the manifest's node 1"
        );
        assert_eq!(
            document.node(NodeId(1)).map(|node| node.name.clone()),
            Some("Hero".to_owned())
        );
    }

    #[test]
    fn a_drawing_is_saved_as_a_whole_and_its_shapes_are_no_layers() {
        const PAGE: &str = r##"<main data-spool-id="page" style="width: 400px; height: 300px">
  <svg data-spool-id="art" style="position: absolute; left: 20px; top: 10px; width: 200px; height: 100px" viewBox="0 0 100 50">
    <path id="page" d="M0 0 C 20 40 60 40 90 0 Z" fill="#0044ff"/>
    <text x="10" y="40" font-size="8" transform="rotate(-8)">Blue</text>
  </svg>
</main>
"##;
        let root = std::env::temp_dir().join(format!("spool-drawing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a folder");
        let sources = [("index.html".to_owned(), PAGE.to_owned())].into();
        let manifest = reader::adopt(&Manifest::default(), &sources).expect("layers");
        std::fs::write(root.join("index.html"), PAGE).expect("written");
        let yaml = manifest.to_yaml().expect("a list");
        std::fs::write(root.join("lamine.yaml"), &yaml).expect("written");
        let open = || crate::project_open::open_project(&root).expect("opens");
        let html = || std::fs::read_to_string(root.join("index.html")).expect("there");

        let mut live = open().engine.document;
        let saved = save_engine_document(&root, &live).expect("saves");
        assert!(saved.unsupported.is_empty(), "{:?}", saved.unsupported);
        assert_eq!(html(), PAGE);
        let listed = std::fs::read_to_string(root.join("lamine.yaml")).expect("there");
        assert_eq!(listed, yaml);

        // Moved and copied, as when a branch is merged into another design.
        let art = live.nodes().find(|node| node.name == "Art").expect("art");
        let (id, parent) = (art.id, art.parent.expect("in the page"));
        let mut copy = art.clone();
        let art = live.node_mut(id).expect("art");
        art.transform = figcraft_doc::geom::Affine::translate((44.0, 10.0));
        copy.id = NodeId(900);
        copy.name = "Copy".to_owned();
        copy.children.clear();
        live.insert(copy, parent, None).expect("copied");
        let saved = save_engine_document(&root, &live).expect("saves");
        assert!(saved.unsupported.is_empty(), "{:?}", saved.unsupported);
        assert!(html().contains("left: 44px"));
        let back = open().engine.document;
        let copy = back.nodes().find(|node| node.name == "Copy");
        let copy = copy.expect("the copy");
        assert_eq!(copy.width, 200.0);
        assert_eq!(back.subtree(copy.id).len(), back.subtree(id).len());

        // A change in one is said, not lost without a word.
        let mut live = back.clone();
        let shapes = back.subtree(id).into_iter();
        let shape = shapes.max_by_key(|id| back.node(*id).is_some_and(|node| node.name == "page"));
        let shape = live.node_mut(shape.expect("a shape")).expect("a shape");
        shape.fills = vec![Paint::solid(Color::BLACK)];
        let saved = save_engine_document(&root, &live).expect("saves");
        let said: Vec<&str> = saved.unsupported.iter().map(|edit| edit.kind).collect();
        assert_eq!(said, ["drawing"]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn an_untouched_project_asks_for_nothing() {
        let root = scratch("cascade");
        let (project, document) = project_and_document(&root);
        let edits = edits(&document, &project);
        assert!(
            edits.edits.is_empty(),
            "a project nobody edited produces no edits: {:?}",
            edits.edits
        );
        assert!(edits.unsupported.is_empty(), "{:?}", edits.unsupported);
    }

    #[test]
    fn a_changed_fill_asks_for_the_property_that_changed() {
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        let node = document.node_mut(hero).expect("the hero is there");
        node.fills = vec![Paint::solid(Color::from_rgb8_const(0xff, 0x00, 0x00))];

        let edits = edits(&document, &project);
        assert_eq!(
            styles_for(&edits, "spool-frame-hero"),
            vec![("background-color".to_owned(), "#ff0000".to_owned())],
            "one property changed, so one edit: {:?}",
            edits.edits
        );
    }

    #[test]
    fn the_change_lands_in_the_declaration_that_won_the_cascade() {
        // The round trip. `#hero` (base.css, an id) and `.theme` (theme.css, a
        // class) both declare a background for the hero, and the id wins. The
        // edit has to land in the declaration that won, or the file on disk
        // would go on naming a different owner for the value than the editor
        // is drawing.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        document.node_mut(hero).expect("the hero is there").fills =
            vec![Paint::solid(Color::from_rgb8_const(0x00, 0x66, 0x33))];

        let outcome = save_engine_document(&root, &document).expect("the save succeeds");
        assert!(outcome.unsupported.is_empty(), "{:?}", outcome.unsupported);
        assert!(outcome.notes.is_empty(), "{:?}", outcome.notes);

        let base = std::fs::read_to_string(root.join("base.css")).expect("base.css");
        let theme = std::fs::read_to_string(root.join("theme.css")).expect("theme.css");
        assert!(
            base.contains("background: #006633;"),
            "the winning declaration was rewritten: {base}"
        );
        assert!(
            base.contains("background: #ffffff;"),
            "the other rule in the same file was left alone: {base}"
        );
        assert!(
            theme.contains("background: #0000ff;"),
            "the losing declaration was left alone: {theme}"
        );
        assert_eq!(
            theme,
            std::fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("fixtures")
                    .join("cascade")
                    .join("theme.css")
            )
            .expect("the committed fixture"),
            "the losing stylesheet is byte-identical"
        );
    }

    /// The open document keeps its layers' ids while the project loses one. Ids counted by
    /// position moved up on disk, so the next save took each layer for the one after it.
    #[test]
    fn deleting_a_layer_leaves_the_others_who_they_are_on_the_next_save() {
        let root = scratch("landing.spool");
        let (project, mut document) = project_and_document(&root);
        let layers = || {
            let project = read_project(&root).expect("the project reads");
            let nodes = project.manifest.nodes;
            let names = nodes.into_iter().map(|node| (node.key, node.name));
            names.collect::<BTreeMap<String, String>>()
        };
        let mut expected = layers();
        let gone = project
            .manifest
            .nodes
            .iter()
            .find(|node| node.parent.is_some() && node.children.is_empty())
            .expect("a layer with nothing in it");
        expected.remove(&gone.key);
        document.remove(NodeId(gone.id));
        save_engine_document(&root, &document).expect("the first save succeeds");
        assert_eq!(layers(), expected);
        let outcome = save_engine_document(&root, &document).expect("the second save succeeds");
        assert_eq!(
            outcome.written,
            Vec::<PathBuf>::new(),
            "nothing changed since"
        );
        assert_eq!(layers(), expected);
    }

    #[test]
    fn a_second_save_writes_nothing() {
        // The baseline is the source as it stands now, so a save that has
        // already been applied is not applied a second time.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        document.node_mut(hero).expect("the hero is there").fills =
            vec![Paint::solid(Color::from_rgb8_const(0x00, 0x66, 0x33))];

        save_engine_document(&root, &document).expect("the first save succeeds");
        let outcome = save_engine_document(&root, &document).expect("the second save succeeds");
        assert!(
            outcome.written.is_empty(),
            "nothing changed, so nothing was written: {:?}",
            outcome.written
        );
    }

    #[test]
    fn a_drawn_shape_survives_a_save_and_a_reopen_in_a_version_one_project() {
        // The same round trip for the other metadata format. A version 1 file
        // is written from the editor's own structure, so the shape needs a
        // record there too.
        let root = scratch("landing");
        let (project, mut document) = project_and_document(&root);
        let frame = engine_id(&project, "spool-frame-root");
        let created = document
            .create(
                frame,
                NodeKind::Rectangle,
                "Rectangle 1",
                10.0,
                20.0,
                120.0,
                60.0,
            )
            .expect("the engine creates the node");

        let outcome = save_engine_document(&root, &document).expect("the save succeeds");
        assert!(outcome.unsupported.is_empty(), "{:?}", outcome.unsupported);

        let yaml = std::fs::read_to_string(root.join("lamine.yaml")).expect("lamine.yaml");
        assert!(
            yaml.contains(&format!("spool-node-{}", created.0)),
            "the shape has a record: {yaml}"
        );
        assert!(
            yaml.starts_with("version: 1"),
            "and it is still a version 1 file"
        );

        let reopened = read_project(&root).expect("the project reads again");
        let read = reader::read_with_diagnostics(&reopened.manifest, &reopened.sources)
            .expect("the saved source compiles");
        let node = read
            .document
            .node(created)
            .expect("the shape is in the reopened document");
        assert_eq!(node.name, "Rectangle 1");
        assert_eq!(node.width, 120.0);
        assert_eq!(node.height, 60.0);
        assert_eq!(node.parent, Some(frame));
    }

    #[test]
    fn a_drawn_text_node_keeps_its_words() {
        // The words are the element's own text, and the size and the colour
        // are the two properties the reader needs to compile the text.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        let created = document
            .create(
                hero,
                NodeKind::Text(figcraft_doc::Shared::new(figcraft_doc::TextData::default())),
                "Text 1",
                10.0,
                20.0,
                100.0,
                20.0,
            )
            .expect("the engine creates the node");
        if let Some(text) = document
            .node_mut(created)
            .expect("the node is there")
            .kind
            .text_mut()
        {
            text.characters = "Hello".to_owned();
        }

        let outcome = save_engine_document(&root, &document).expect("the save succeeds");
        assert!(outcome.unsupported.is_empty(), "{:?}", outcome.unsupported);

        let html = std::fs::read_to_string(root.join("index.html")).expect("index.html");
        assert!(
            html.contains(">Hello</div>"),
            "the words are authored: {html}"
        );

        let reopened = read_project(&root).expect("the project reads again");
        let read = reader::read_with_diagnostics(&reopened.manifest, &reopened.sources)
            .expect("the saved source compiles");
        let node = read
            .document
            .node(created)
            .expect("the text is in the reopened document");
        let text = node.kind.text().expect("it is a text node");
        assert_eq!(text.characters, "Hello");
    }

    #[test]
    fn the_metadata_is_edited_and_not_rewritten() {
        // The author's own file is edited, not rewritten: the comment the
        // project carries about itself stays, and only the record that
        // changed is written out again.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        document
            .create(
                hero,
                NodeKind::Rectangle,
                "Rectangle 1",
                0.0,
                0.0,
                10.0,
                10.0,
            )
            .expect("the engine creates the node");

        let outcome = save_engine_document(&root, &document).expect("the save succeeds");
        assert!(outcome.unsupported.is_empty(), "{:?}", outcome.unsupported);
        assert!(
            outcome.notes.is_empty(),
            "the metadata was edited, not re-encoded: {:?}",
            outcome.notes
        );

        let yaml = std::fs::read_to_string(root.join("lamine.yaml")).expect("lamine.yaml");
        assert!(
            yaml.contains("# This fixture exists to make one CSS bug VISIBLE"),
            "the project's own comment survives: {yaml}"
        );
        assert!(
            yaml.contains("# Equal specificity in both sheets, so link order decides."),
            "and so does the one between two records: {yaml}"
        );
        assert!(
            yaml.contains("color_profile: srgb"),
            "and the document-level fact: {yaml}"
        );
    }

    #[test]
    fn a_node_the_engine_created_is_authored_rather_than_reported() {
        // The bug this whole change exists for: a shape the user drew has no
        // source binding, and a save that had nowhere to put it left the
        // project byte-identical. It is new content, so it is authored: an
        // element in the markup and a record in the metadata.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        // A node the engine made for itself: a fresh id above every id the
        // manifest uses, and no manifest record behind it.
        let created = document
            .create(
                document.current_page.expect("a page"),
                NodeKind::Rectangle,
                "Rectangle 1",
                10.0,
                10.0,
                20.0,
                20.0,
            )
            .expect("the engine creates the node");
        assert!(
            project.manifest.node(created).is_none(),
            "the manifest does not describe it"
        );

        let edits = edits(&document, &project);
        let creates: Vec<&SourceEdit> = edits
            .edits
            .iter()
            .filter(|edit| matches!(edit, SourceEdit::Create { .. }))
            .collect();
        assert_eq!(creates.len(), 1, "{:?}", edits.edits);
        match creates[0] {
            SourceEdit::Create { node, element } => {
                assert_eq!(
                    node.as_str(),
                    format!("spool-node-{}", created.0),
                    "the node is written under an identity of its own"
                );
                assert_eq!(element.tag, "div");
                let width = element
                    .declarations
                    .iter()
                    .find(|(property, _)| property == "width")
                    .map(|(_, value)| value.clone());
                assert_eq!(width.as_deref(), Some("20px"), "{:?}", element);
            }
            other => panic!("expected a creation, got {other:?}"),
        }
        assert!(
            edits.unsupported.is_empty(),
            "a node that can be authored is not reported: {:?}",
            edits.unsupported
        );
    }

    // ── The round trip that matters ──────────────────────────────────────
    //
    // A shape the user drew has to come back after a save: the same size,
    // the same colour, the same name, in the same place in the hierarchy.
    // These are the cases the whole change exists for.

    /// The colour a node paints with.
    fn fill_of(node: &Node) -> Option<Color> {
        solid(node.fills.first())
    }

    #[test]
    fn a_drawn_shape_survives_a_save_and_a_reopen() {
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        let created = document
            .create(
                hero,
                NodeKind::Rectangle,
                "Rectangle 1",
                10.0,
                20.0,
                120.0,
                60.0,
            )
            .expect("the engine creates the node");
        document.node_mut(created).expect("the node is there").fills =
            vec![Paint::solid(Color::from_rgb8_const(0x33, 0x66, 0x99))];

        let outcome = save_engine_document(&root, &document).expect("the save succeeds");
        assert!(outcome.unsupported.is_empty(), "{:?}", outcome.unsupported);

        // The markup carries the element, with the identity the metadata
        // binds to.
        let key = format!("spool-node-{}", created.0);
        let html = std::fs::read_to_string(root.join("index.html")).expect("index.html");
        assert!(
            html.contains(&format!("data-spool-id=\"{key}\"")),
            "the shape has an element: {html}"
        );
        assert!(
            html.contains("width: 120px"),
            "the size is authored, not guessed: {html}"
        );
        assert!(
            html.contains("background-color: #336699"),
            "the fill is authored, not guessed: {html}"
        );

        // The metadata carries the record.
        let yaml = std::fs::read_to_string(root.join("lamine.yaml")).expect("lamine.yaml");
        assert!(yaml.contains(&key), "the shape has a record: {yaml}");

        // And the project opens again with the shape in it, exactly as it was.
        let reopened = read_project(&root).expect("the project reads again");
        let read = reader::read_with_diagnostics(&reopened.manifest, &reopened.sources)
            .expect("the saved source compiles");
        let node = read
            .document
            .node(created)
            .expect("the shape is in the reopened document");
        assert_eq!(node.name, "Rectangle 1", "the name survives");
        assert_eq!(node.width, 120.0, "the width survives");
        assert_eq!(node.height, 60.0, "the height survives");
        assert_eq!(
            fill_of(node),
            Some(Color::from_rgb8_const(0x33, 0x66, 0x99)),
            "the fill survives"
        );
        assert_eq!(
            node.parent,
            Some(hero),
            "it is a child of the frame it was drawn in"
        );
        let frame = read.document.node(hero).expect("the frame is there");
        assert!(
            frame.children.contains(&created),
            "and the frame lists it, so the paint order is stated: {:?}",
            frame.children
        );
    }

    #[test]
    fn the_saved_project_opens_again_with_the_shape_in_it() {
        // The whole project, opened the way the editor opens it: the saved
        // HTML is well-formed, the saved CSS compiles, and the shape is one
        // of the layers the editor draws.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        let created = document
            .create(
                hero,
                NodeKind::Rectangle,
                "Rectangle 1",
                10.0,
                20.0,
                120.0,
                60.0,
            )
            .expect("the engine creates the node");

        save_engine_document(&root, &document).expect("the save succeeds");

        let opened = crate::project_open::open_project(&root).expect("the saved project opens");
        assert!(opened.unrendered.is_empty(), "{:?}", opened.unrendered);
        let node = opened
            .engine
            .document
            .node(created)
            .expect("the shape is in the engine's document");
        assert_eq!(node.name, "Rectangle 1");
        assert_eq!(node.width, 120.0);
        assert_eq!(node.height, 60.0);
        assert_eq!(node.parent, Some(hero));
    }

    #[test]
    fn a_second_save_after_a_drawn_shape_writes_nothing() {
        // The save has to converge: the shape that was written back is the
        // shape the source now says, so the next comparison finds nothing to
        // change and the project does not grow on every save.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        document
            .create(
                hero,
                NodeKind::Rectangle,
                "Rectangle 1",
                10.0,
                20.0,
                120.0,
                60.0,
            )
            .expect("the engine creates the node");

        save_engine_document(&root, &document).expect("the first save succeeds");
        let outcome = save_engine_document(&root, &document).expect("the second save succeeds");
        assert!(
            outcome.written.is_empty(),
            "nothing changed, so nothing was written: {:?}",
            outcome.written
        );
    }

    #[test]
    fn one_node_that_cannot_be_authored_does_not_stop_the_rest_of_the_document() {
        // A vector has no HTML spelling this editor can write yet. It is
        // reported — and everything else in the document is still written.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        let vector = document
            .create(
                hero,
                NodeKind::Vector {
                    network: figcraft_doc::Shared::new(figcraft_doc::VectorNetwork::default()),
                },
                "Vector 1",
                0.0,
                0.0,
                10.0,
                10.0,
            )
            .expect("the engine creates the node");
        let shape = document
            .create(
                hero,
                NodeKind::Rectangle,
                "Rectangle 1",
                0.0,
                0.0,
                10.0,
                10.0,
            )
            .expect("the engine creates the node");

        let outcome = save_engine_document(&root, &document).expect("the save succeeds");
        assert_eq!(outcome.unsupported.len(), 1, "{:?}", outcome.unsupported);
        assert!(
            outcome.unsupported[0].reason.contains("vector"),
            "{}",
            outcome.unsupported[0].reason
        );

        // The shape the editor could express is in the source, and the one
        // it could not is not.
        let html = std::fs::read_to_string(root.join("index.html")).expect("index.html");
        assert!(
            html.contains(&format!("data-spool-id=\"spool-node-{}\"", shape.0)),
            "the shape that can be authored is written: {html}"
        );
        assert!(
            !html.contains(&format!("data-spool-id=\"spool-node-{}\"", vector.0)),
            "the one that cannot is not: {html}"
        );
    }

    #[test]
    fn an_edited_authored_node_and_a_drawn_one_are_both_saved() {
        // The change to a node the source describes is still written the way
        // it always was — in the declaration that won the cascade — and the
        // shape the user drew is written beside it.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        document.node_mut(hero).expect("the hero is there").fills =
            vec![Paint::solid(Color::from_rgb8_const(0x00, 0x66, 0x33))];
        let created = document
            .create(
                hero,
                NodeKind::Rectangle,
                "Rectangle 1",
                0.0,
                0.0,
                10.0,
                10.0,
            )
            .expect("the engine creates the node");

        let outcome = save_engine_document(&root, &document).expect("the save succeeds");
        assert!(outcome.unsupported.is_empty(), "{:?}", outcome.unsupported);

        let base = std::fs::read_to_string(root.join("base.css")).expect("base.css");
        assert!(
            base.contains("background: #006633;"),
            "the authored declaration was rewritten: {base}"
        );
        let html = std::fs::read_to_string(root.join("index.html")).expect("index.html");
        assert!(
            html.contains(&format!("data-spool-id=\"spool-node-{}\"", created.0)),
            "and the shape the user drew is in the source: {html}"
        );
    }

    #[test]
    fn a_drawn_line_keeps_the_stroke_facts_css_cannot_say() {
        // The weight and the colour are the CSS's; where the stroke sits is
        // the metadata's, and a line's stroke is centred on its path.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        let created = document
            .create(hero, NodeKind::Line, "Line 1", 10.0, 20.0, 100.0, 0.0)
            .expect("the engine creates the node");

        let outcome = save_engine_document(&root, &document).expect("the save succeeds");
        assert!(outcome.unsupported.is_empty(), "{:?}", outcome.unsupported);

        let html = std::fs::read_to_string(root.join("index.html")).expect("index.html");
        assert!(
            html.contains("border: 1px solid #000000"),
            "the stroke's weight and colour are authored: {html}"
        );
        let yaml = std::fs::read_to_string(root.join("lamine.yaml")).expect("lamine.yaml");
        assert!(
            yaml.contains("align: center"),
            "where the stroke sits is the metadata's: {yaml}"
        );

        let reopened = read_project(&root).expect("the project reads again");
        let read = reader::read_with_diagnostics(&reopened.manifest, &reopened.sources)
            .expect("the saved source compiles");
        let node = read
            .document
            .node(created)
            .expect("the line is in the reopened document");
        assert_eq!(node.stroke.weight, 1.0, "the weight comes from the border");
        assert_eq!(
            node.stroke.align,
            figcraft_doc::StrokeAlign::Center,
            "and the alignment comes from the metadata"
        );
    }

    #[test]
    fn two_shapes_with_the_same_name_are_both_saved() {
        // two layers called "Rectangle" does not open — so the second one is
        // given a number rather than the save failing.
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        let first = document
            .create(hero, NodeKind::Rectangle, "Rectangle", 0.0, 0.0, 10.0, 10.0)
            .expect("the engine creates the node");
        let second = document
            .create(hero, NodeKind::Rectangle, "Rectangle", 0.0, 0.0, 10.0, 10.0)
            .expect("the engine creates the node");

        let outcome = save_engine_document(&root, &document).expect("the save succeeds");
        assert!(outcome.unsupported.is_empty(), "{:?}", outcome.unsupported);

        let reopened = read_project(&root).expect("the project reads again");
        let read = reader::read_with_diagnostics(&reopened.manifest, &reopened.sources)
            .expect("the saved source compiles");
        let names: Vec<String> = [first, second]
            .iter()
            .map(|id| {
                read.document
                    .node(*id)
                    .map(|node| node.name.clone())
                    .unwrap_or_default()
            })
            .collect();
        assert_eq!(
            names,
            vec!["Rectangle".to_owned(), "Rectangle 2".to_owned()]
        );
    }

    #[test]
    fn a_node_that_left_the_document_takes_its_element_with_it() {
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let swatch = engine_id(&project, "spool-frame-swatch-a");
        remove_node(&mut document, swatch);

        let edits = edits(&document, &project);
        let removals: Vec<&SourceEdit> = edits
            .edits
            .iter()
            .filter(|edit| matches!(edit, SourceEdit::Remove { .. }))
            .collect();
        assert_eq!(removals.len(), 1, "{:?}", edits.edits);
        match removals[0] {
            SourceEdit::Remove { node, file } => {
                assert_eq!(node.as_str(), "spool-frame-swatch-a");
                assert_eq!(file, "index.html");
            }
            other => panic!("expected a removal, got {other:?}"),
        }
    }

    /// Take a node out of the document, the way the engine's delete does.
    fn remove_node(document: &mut Document, id: NodeId) {
        document.remove(id).expect("the node is in the document");
    }

    #[test]
    fn a_text_change_asks_for_the_text() {
        let root = scratch("cascade");
        let (project, mut document) = project_and_document(&root);
        let note = engine_id(&project, "spool-frame-note");
        let node = document.node_mut(note).expect("the note is there");
        match &mut node.kind {
            NodeKind::Text(text) => text.characters = "Changed".to_owned(),
            other => panic!("the note is a text node, not {other:?}"),
        }

        let edits = edits(&document, &project);
        let texts: Vec<&SourceEdit> = edits
            .edits
            .iter()
            .filter(|edit| matches!(edit, SourceEdit::Text { .. }))
            .collect();
        assert_eq!(texts.len(), 1, "{:?}", edits.edits);
        match texts[0] {
            SourceEdit::Text { node, text } => {
                assert_eq!(node.as_str(), "spool-frame-note");
                assert_eq!(text, "Changed");
            }
            other => panic!("expected a text edit, got {other:?}"),
        }
    }

    #[test]
    fn a_node_the_metadata_describes_and_the_source_does_not_carry_is_authored() {
        // The identity is in the metadata and the element is not in the
        // source: that is a created node, and it is the one case where the
        // save has to write an element rather than change one.
        let root = scratch("cascade");
        let (project, document) = project_and_document(&root);
        let mut manifest = project.manifest.clone();
        let record = manifest
            .nodes
            .iter_mut()
            .find(|record| record.key == "spool-frame-swatch-a")
            .expect("the swatch is described");
        record.binding.selector = "[data-spool-id=\"not-in-the-source\"]".to_owned();
        let mut project = project;
        project.manifest = manifest;

        let edits = edits(&document, &project);
        let creates: Vec<&SourceEdit> = edits
            .edits
            .iter()
            .filter(|edit| matches!(edit, SourceEdit::Create { .. }))
            .collect();
        assert_eq!(creates.len(), 1, "{:?}", edits.edits);
        match creates[0] {
            SourceEdit::Create { node, element } => {
                assert_eq!(node.as_str(), "spool-frame-swatch-a");
                assert_eq!(element.tag, "div");
                let width = element
                    .declarations
                    .iter()
                    .find(|(property, _)| property == "width")
                    .map(|(_, value)| value.clone());
                assert_eq!(width.as_deref(), Some("200px"), "{:?}", element);
            }
            other => panic!("expected a creation, got {other:?}"),
        }
    }

    #[test]
    fn the_projected_document_is_the_document_on_disk() {
        // The projection has to reproduce the structure exactly, or a save
        // would think the structure changed and rewrite the metadata.
        let root = scratch("cascade");
        let (project, document) = project_and_document(&root);
        let projected = persistent_document(&document, &project);
        assert_eq!(
            projected.structure, project.document.structure,
            "an untouched project projects onto itself"
        );
    }

    // ── The auto layout ────────────────────────────────────────────────────
    //
    // The layout is Owner A: the source expresses it as a flex container, and
    // the save has to write back the same spellings the reader compiles. These
    // cases are the round trip, because a layout that is not written back is a
    // layout that is gone on the next open.

    /// The metadata of the layout fixture: a frame with one child.
    const LAYOUT_METADATA: &str = r#"version: 2
nodes:
  - id: 1
    key: spool-frame-hero
    name: Hero
    kind: frame
    children:
      - 2
    binding:
      file: index.html
      selector: "[data-spool-id=\"spool-frame-hero\"]"
  - id: 2
    key: spool-frame-label
    name: Label
    kind: frame
    parent: 1
    binding:
      file: index.html
      selector: "[data-spool-id=\"spool-frame-label\"]"
color_profile: srgb
"#;

    /// The markup of the layout fixture.
    const LAYOUT_MARKUP: &str = r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8" />
    <link rel="stylesheet" href="styles.css" />
  </head>
  <body>
    <div id="hero" data-spool-id="spool-frame-hero">
      <div id="label" data-spool-id="spool-frame-label"></div>
    </div>
  </body>
</html>
"#;

    /// A stylesheet with no flex container in it.
    const NO_LAYOUT_CSS: &str = "\
#hero { width: 320px; height: 200px; }
#label { position: absolute; left: 20px; top: 30px; width: 80px; height: 40px; }
";

    /// A stylesheet whose frame is a flex container.
    const FLEX_CSS: &str = "\
#hero { display: flex; flex-direction: row; gap: 10px; padding: 10px; width: 320px; height: 200px; }
#label { position: absolute; left: 20px; top: 30px; width: 80px; height: 40px; }
";

    /// A throwaway project with the fixture's markup and a stylesheet of our own.
    ///
    /// Written rather than copied from a fixture, because the point of these
    /// cases is one declaration in one file, and a committed fixture that
    /// carried a layout would carry it into every case.
    fn layout_project(name: &str, css: &str) -> PathBuf {
        let to = std::env::temp_dir().join(format!(
            "spool-layout-{name}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&to);
        std::fs::create_dir_all(&to).expect("create project");
        std::fs::write(to.join("lamine.yaml"), LAYOUT_METADATA).expect("write metadata");
        std::fs::write(to.join("index.html"), LAYOUT_MARKUP).expect("write html");
        std::fs::write(to.join("styles.css"), css).expect("write css");
        to
    }

    /// Compile the project, run one engine command, save, and compile again.
    ///
    /// The last compile is the point: it is what a reopen sees, so the layout
    /// it holds has to be the layout the editor was showing.
    fn save_and_recompile(
        root: &Path,
        command: &str,
        params: serde_json::Value,
    ) -> (Document, Document) {
        let project = read_project(root).expect("the project reads");
        let read = reader::read_with_diagnostics(&project.manifest, &project.sources)
            .expect("the source compiles");
        let mut session = figcraft_engine::Session::with_document(read.document);
        session
            .execute(command, &params)
            .expect("the engine accepts the command");
        let live = session.doc().expect("the engine's document").clone();
        let outcome = save_engine_document(root, &live).expect("the save succeeds");
        assert!(outcome.unsupported.is_empty(), "{:?}", outcome.unsupported);
        assert!(outcome.notes.is_empty(), "{:?}", outcome.notes);

        let project = read_project(root).expect("the project reads again");
        let read = reader::read_with_diagnostics(&project.manifest, &project.sources)
            .expect("the saved source compiles");
        (live, read.document)
    }

    /// The layout of one node, in the document the editor was showing.
    fn live_layout(document: &Document, id: NodeId) -> AutoLayout {
        document
            .node(id)
            .and_then(|node| node.layout.clone())
            .expect("the frame has an auto layout")
    }

    /// The layout of one node, in the document the source compiles to.
    fn recompiled_layout(document: &Document, id: NodeId) -> AutoLayout {
        document
            .node(id)
            .and_then(|node| node.layout.clone())
            .expect("the recompiled frame has an auto layout")
    }

    #[test]
    fn an_added_auto_layout_is_written_back_to_the_source() {
        // The bug this whole file exists for: the panel adds an auto layout,
        // the save says there is nothing to write, and the layout is gone on
        // the next open.
        let root = layout_project("add", NO_LAYOUT_CSS);
        let (live, recompiled) =
            save_and_recompile(&root, "layout.add", serde_json::json!({ "ids": [1] }));

        let live_layout = live_layout(&live, NodeId(1));
        let recompiled = recompiled_layout(&recompiled, NodeId(1));
        assert_eq!(
            recompiled, live_layout,
            "the layout the source compiles to is the layout the editor was showing"
        );

        let html = std::fs::read_to_string(root.join("index.html")).expect("read html");
        assert!(
            html.contains("display: flex"),
            "the source says the frame is a flex container now: {html}"
        );
    }

    #[test]
    fn a_changed_auto_layout_is_changed_in_place() {
        // The same round trip for a project that already says `display: flex`.
        // The change is made in the declaration the author wrote, not by adding
        // a second one beside it.
        let root = layout_project("change", FLEX_CSS);
        let (live, recompiled) = save_and_recompile(
            &root,
            "node.set",
            serde_json::json!({ "ids": [1], "props": { "layout": "vertical" } }),
        );

        let live_layout = live_layout(&live, NodeId(1));
        let recompiled = recompiled_layout(&recompiled, NodeId(1));
        assert_eq!(
            recompiled, live_layout,
            "the layout the source compiles to is the layout the editor was showing"
        );

        let css = std::fs::read_to_string(root.join("styles.css")).expect("read css");
        assert!(
            css.contains("flex-direction: column"),
            "the declaration the author wrote was changed: {css}"
        );
        assert_eq!(
            css.matches("display: flex").count(),
            1,
            "the flex container is not declared twice: {css}"
        );
        assert_eq!(
            css.matches("flex-direction").count(),
            1,
            "the direction is not declared twice: {css}"
        );
    }

    #[test]
    fn a_changed_auto_layout_writes_the_gaps_and_the_padding() {
        // The gap and the padding are the two numbers the panel shows, and both
        // have to survive the round trip.
        let root = layout_project("numbers", FLEX_CSS);
        let (live, recompiled) = save_and_recompile(
            &root,
            "node.set",
            serde_json::json!({
                "ids": [1],
                "props": { "gap": 24.0, "padding": [1.0, 2.0, 3.0, 4.0] }
            }),
        );

        let live_layout = live_layout(&live, NodeId(1));
        let recompiled = recompiled_layout(&recompiled, NodeId(1));
        assert_eq!(
            recompiled, live_layout,
            "the layout the source compiles to is the layout the editor was showing"
        );
        assert_eq!(live_layout.gap, 24.0);
        assert_eq!(live_layout.padding, [1.0, 2.0, 3.0, 4.0]);

        let css = std::fs::read_to_string(root.join("styles.css")).expect("read css");
        assert!(
            css.contains("padding: 1px 2px 3px 4px"),
            "the padding the author wrote was changed: {css}"
        );
        // The gap is two axes, and one shorthand cannot say two different
        // gaps, so the axis that changed is written as the longhand it is.
        let html = std::fs::read_to_string(root.join("index.html")).expect("read html");
        assert!(
            html.contains("column-gap: 24px"),
            "the axis that changed was written: {html}"
        );
    }

    #[test]
    fn the_padding_spellings_round_trip_exactly() {
        // Every form the shorthand can take, and the mixed one that needs all
        // four sides spelled out.
        for padding in [
            [4.0, 4.0, 4.0, 4.0],
            [4.0, 8.0, 4.0, 8.0],
            [1.0, 2.0, 3.0, 4.0],
        ] {
            let root = layout_project("padding", FLEX_CSS);
            let (live, recompiled) = save_and_recompile(
                &root,
                "node.set",
                serde_json::json!({
                    "ids": [1],
                    "props": { "padding": padding }
                }),
            );
            let live_layout = live_layout(&live, NodeId(1));
            let recompiled = recompiled_layout(&recompiled, NodeId(1));
            assert_eq!(
                recompiled.padding, live_layout.padding,
                "the padding {padding:?} round trips exactly"
            );
            assert_eq!(live_layout.padding, padding);
        }
    }

    #[test]
    fn a_second_save_after_a_layout_writes_nothing() {
        // The save has to converge: the layout that was written back is the
        // layout the source now says, so the next comparison finds nothing to
        // change and the CSS does not grow on every save.
        let root = layout_project("converge", NO_LAYOUT_CSS);
        let (live, _) = save_and_recompile(&root, "layout.add", serde_json::json!({ "ids": [1] }));
        let project = read_project(&root).expect("the project reads");
        let read = reader::read_with_diagnostics(&project.manifest, &project.sources)
            .expect("the saved source compiles");
        let edits = edits(&live, &project);
        assert!(
            edits.edits.is_empty(),
            "the layout is in the source now, so there is nothing to write: {:?}",
            edits.edits
        );
        assert!(edits.unsupported.is_empty(), "{:?}", edits.unsupported);
        // And the source the first save wrote compiles to the same layout.
        let recompiled = read
            .document
            .node(NodeId(1))
            .and_then(|node| node.layout.clone())
            .expect("the recompiled frame has an auto layout");
        assert_eq!(recompiled, live_layout(&live, NodeId(1)));
    }

    /// The layout fixture with its label in the flow, and no height on the frame.
    const FLOW_CSS: &str = "\
#hero { display: flex; flex-direction: column; padding: 16px; width: 320px; }
#label { width: 80px; height: 40px; }
";

    /// The project as the app opens it.
    fn opened(root: &Path) -> (SourceProject, Document) {
        let project = read_project(root).expect("the project reads");
        let opened = crate::project_open::open_project(root).expect("it opens");
        (project, opened.engine.document)
    }

    #[test]
    fn an_opened_flex_page_is_laid_out_and_saves_nothing() {
        let root = layout_project("opened", FLOW_CSS);
        let (project, document) = opened(&root);
        let hero = document.node(engine_id(&project, "spool-frame-hero"));
        let label = document.node(engine_id(&project, "spool-frame-label"));
        let (hero, label) = (hero.expect("the frame"), label.expect("the label"));
        let at = figcraft_geom::translation(label.transform);
        assert_eq!((at.x, at.y), (16.0, 16.0), "inside the padding");
        assert_eq!((hero.width, hero.height), (320.0, 72.0), "around the label");

        let edits = edits(&document, &project);
        assert!(edits.edits.is_empty(), "{:?}", edits.edits);
        assert!(edits.unsupported.is_empty(), "{:?}", edits.unsupported);
        let outcome = save_engine_document(&root, &document).expect("saves");
        assert!(outcome.written.is_empty(), "{:?}", outcome.written);
    }

    #[test]
    fn a_resize_is_saved_on_the_side_the_layout_does_not_work_out() {
        let root = layout_project("resized", FLOW_CSS);
        let (project, document) = opened(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        let label = engine_id(&project, "spool-frame-label");
        let mut session = figcraft_engine::Session::with_document(document);
        for (id, props) in [
            (hero, serde_json::json!({ "width": 400.0 })),
            (label, serde_json::json!({ "height": 60.0 })),
        ] {
            let params = serde_json::json!({ "ids": [id], "props": props });
            session.execute("node.set", &params).expect("resized");
        }
        let live = session.doc().expect("the document").clone();
        assert_eq!(live.node(hero).map(|n| n.height), Some(92.0), "it follows");
        save_engine_document(&root, &live).expect("saves");
        let css = std::fs::read_to_string(root.join("styles.css")).expect("the stylesheet");
        let html = std::fs::read_to_string(root.join("index.html")).expect("the page");
        let source = format!("{css}{html}");
        assert!(source.contains("400px"), "{source}");
        assert!(source.contains("60px"), "{source}");
        assert!(!source.contains("92px"), "worked out, not saved: {source}");

        let (_, again) = opened(&root);
        for id in [hero, label] {
            let size = |doc: &Document| doc.node(id).map(|n| (n.width, n.height));
            assert_eq!(size(&again), size(&live));
        }
    }

    #[test]
    fn a_grid_layout_is_reported_rather_than_written() {
        // A grid has no CSS spelling. The manifest owns it, and the writer
        // does not rewrite the manifest's layout, so the change is reported
        // rather than turned into a flex container that says the opposite.
        let root = layout_project("grid", NO_LAYOUT_CSS);
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        let layout = AutoLayout {
            mode: LayoutMode::Grid,
            ..AutoLayout::default()
        };
        document.node_mut(hero).expect("the hero is there").layout = Some(layout);

        let edits = edits(&document, &project);
        assert!(
            edits.edits.is_empty(),
            "a grid is not written into CSS: {:?}",
            edits.edits
        );
        assert_eq!(edits.unsupported.len(), 1, "{:?}", edits.unsupported);
        assert!(
            edits.unsupported[0].reason.contains("grid"),
            "{}",
            edits.unsupported[0].reason
        );
    }

    #[test]
    fn a_removed_layout_is_reported_rather_than_lost_silently() {
        // The other direction. The source still declares a flex container, so
        // the layout comes back on a reopen — and the writer cannot take an
        // authored declaration out, so it says so.
        let root = layout_project("removed", FLEX_CSS);
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        document.node_mut(hero).expect("the hero is there").layout = None;

        let edits = edits(&document, &project);
        assert!(
            edits.edits.is_empty(),
            "a layout cannot be taken out of the source: {:?}",
            edits.edits
        );
        assert_eq!(edits.unsupported.len(), 1, "{:?}", edits.unsupported);
        assert!(
            edits.unsupported[0]
                .reason
                .contains("auto layout was removed"),
            "{}",
            edits.unsupported[0].reason
        );
    }

    #[test]
    fn a_project_with_no_layout_produces_no_layout_edit() {
        // The common case: nothing about the layout changed, so the source is
        // not churned.
        let root = layout_project("none", NO_LAYOUT_CSS);
        let (project, document) = project_and_document(&root);
        let edits = edits(&document, &project);
        assert!(
            edits.edits.is_empty(),
            "a project nobody edited produces no edits: {:?}",
            edits.edits
        );
        assert!(edits.unsupported.is_empty(), "{:?}", edits.unsupported);
    }

    #[test]
    fn an_added_auto_layout_asks_for_the_properties_that_changed() {
        // The edits themselves, so a failure says which property was wrong
        // rather than only that the round trip broke.
        let root = layout_project("edits", NO_LAYOUT_CSS);
        let (project, mut document) = project_and_document(&root);
        let hero = engine_id(&project, "spool-frame-hero");
        let layout = AutoLayout {
            mode: LayoutMode::Vertical,
            wrap: true,
            gap: 12.0,
            cross_gap: 6.0,
            padding: [1.0, 2.0, 3.0, 4.0],
            main_align: MainAlign::SpaceBetween,
            cross_align: CrossAlign::Center,
            ..AutoLayout::default()
        };
        document.node_mut(hero).expect("the hero is there").layout = Some(layout);

        let edits = edits(&document, &project);
        let styles = styles_for(&edits, "spool-frame-hero");
        assert_eq!(
            styles,
            vec![
                ("display".to_owned(), "flex".to_owned()),
                ("flex-direction".to_owned(), "column".to_owned()),
                ("flex-wrap".to_owned(), "wrap".to_owned()),
                ("justify-content".to_owned(), "space-between".to_owned()),
                ("align-items".to_owned(), "center".to_owned()),
                ("column-gap".to_owned(), "6px".to_owned()),
                ("row-gap".to_owned(), "12px".to_owned()),
                ("padding".to_owned(), "1px 2px 3px 4px".to_owned()),
            ],
            "one edit per property the layout owns"
        );
    }

    #[test]
    fn a_resize_of_a_layer_the_source_never_sized_is_written_back() {
        // The note has no authored width or height, so the reader reports both
        // as unresolved. A resize in the editor is still a resize: dropping it
        // means the box the user drew is gone on the next open, with nothing
        // said about it.
        let root = scratch("cascade");
        let project = read_project(&root).expect("the project reads");
        let id = engine_id(&project, "spool-frame-note");
        let (live, recompiled) = save_and_recompile(
            &root,
            "node.set",
            serde_json::json!({ "ids": [id], "props": { "width": 120.0, "height": 40.0 } }),
        );
        let live_node = live.node(id).expect("the note is in the live document");
        let back = recompiled
            .node(id)
            .expect("the note is in the recompiled document");
        assert_eq!(
            (back.width, back.height),
            (live_node.width, live_node.height),
            "the size the editor shows is the size the source gives back"
        );
    }
}
