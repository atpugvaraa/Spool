//! The Prototype tab: the prototype's flows, the layers' interactions, the scroll
//! behaviour and the prototype settings — and, on the canvas, the connections
//! between the layers that act on one another.
//!
//! # What this module owns
//!
//! Three things, in one file because they are one thing:
//!
//! 1. **The model.** [`ProtoModel`] reads the engine's [`Document`] and turns the
//!    page's flows, the selected layers' interactions and the prototype's
//!    settings into what the panel shows. [`ProtoAction`] turns a change into
//!    the engine's own command.
//! 2. **The panel.** [`proto_panel`] draws that model and asks the engine for
//!    the changes the user makes.
//! 3. **The prototype mode.** [`proto_connections`] and
//!    [`paint_proto_connections`] are what the canvas draws when the Prototype
//!    tab is open: the noodles from a layer to the frame it acts on.
//!
//! # The reference
//!
//! figcraft's Prototype tab — `crates/ui-egui/src/proto_panel.rs` (the panel),
//! `crates/ui-egui/src/proto_editor.rs` (the editor for one interaction) and
//! `crates/ui-egui/src/proto_canvas.rs` (the connections on the canvas) — is the
//! specification. Its sections, its rows, its order, its labels, its empty
//! state and its actions are mirrored here. The engine's own model is the
//! arbiter: `figcraft_doc::proto` says what an interaction is, and the engine's
//! commands say what a change is.
//!
//! # The source boundary — the answer, and it has three halves
//!
//! Spool is source-backed: HTML and CSS are the authored source and
//! `lamine.yaml` holds the structure. A prototype interaction is a fact about
//! the source, so the question is whether the source can carry one.
//!
//! **Interactions: the source format HAS a spelling, and the engine reads it.**
//! `lamine.yaml` is version 2, and every node record has an `interactions:`
//! list of the engine's own `Interaction` type
//! (`spool_source::manifest::NodeRecord::interactions`). The compiler copies
//! it onto the node (`spool_source::reader::apply_owner_b`), so a project's
//! interactions reach the editor. This is the one Owner B property in the whole
//! schema that is a fact about a prototype rather than about a layer's
//! appearance, and it is already there.
//!
//! **Flows: the source format has a field and the compiler refuses it.**
//! `NodeRecord::flow` exists (`Option<String>`), but
//! `spool_source::reader::insert_node` reports every record that carries one
//! as unresolved — "a prototype flow start has no compiled form yet" — and
//! leaves `NodeKind::Page { flows }` empty. So a source-backed project has no
//! flows to show, and the panel says so rather than inventing one.
//!
//! **And the save path writes neither of them back.** The save path writes the
//! editor's own version 1 metadata (a handful of fields per node) and leaves a
//! version 2 file exactly as it is ("the project's metadata is version 2, which
//! this editor reads but does not rewrite"). There is no `SourceEdit` that
//! carries an interaction, so an interaction added here stays in the editor's
//! document and does not reach `lamine.yaml`.
//!
//! So the honest position, which the panel states where the change is made:
//!
//! - The panel shows the interactions the engine holds, which for a
//!   source-backed project are the ones `lamine.yaml` carried in.
//! - The panel can add, change and remove them, and the change is real in the
//!   editor's document and in the history.
//! - The panel says that the change is not written back to `lamine.yaml` yet,
//!   because it is not, and a panel that pretended otherwise would break the
//!   round trip the architecture forbids.
//!
//! No source format is invented here, and no value is edited that the save
//! path cannot carry.
//!
//! # Where this differs from figcraft, and why
//!
//! - **The interaction editor is inline, not a popover.** figcraft floats the
//!   editor to the left of the panel. Spool's Inspector has no surface that
//!   owns a popover, so the editor opens under the row it belongs to — the
//!   same decision the Styles section made.
//! - **The list is folded per property.** figcraft folds the whole
//!   `Vec<Interaction>`: one difference between two selected layers hides the
//!   entire list. Spool folds per interaction and per field, so a layer that
//!   agrees about the trigger and disagrees about the destination says so on
//!   the destination's row. The one thing folded as a whole is the *number* of
//!   interactions, because two layers with a different number of them have no
//!   one list to show.
//! - **No tooltips.** The panel's buttons carry their names in their debug
//!   selectors rather than in hover text, because Spool has no tooltip
//!   surface yet.
//!
//! # Commands, not mutations
//!
//! Every change leaves through the engine's command surface:
//! `proto.interaction.add`, `proto.interaction.set`,
//! `proto.interaction.remove`, `proto.interaction.clear`, `proto.flow.add`,
//! `proto.flow.rename`, `proto.flow.remove`, `proto.settings`,
//! `proto.preview`, `proto.present` and `node.set`. Nothing here writes to a
//! [`Document`] directly, so an edit made from this panel, from the CLI and
//! from an agent are the same edit and land in the same history.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::color::Color;
use figcraft_doc::proto::{
    Action, DeviceRotation, Direction, Easing, Expr, ExprOp, Flow, Interaction, KeyMods, Overflow,
    OverlayAnchor, OverlayPosition, PrototypeSettings, ScrollPosition, Transition, Trigger,
};
use figcraft_doc::{Document, Node, NodeId, NodeKind, VariableType, VariableValue};
use figcraft_engine::ViewState;
use gpui::{
    canvas, div, point, prelude::*, px, rgb, rgba, size, AnyElement, Bounds, Context, Corners, Div,
    Edges, Hsla, PaintQuad, PathBuilder, Pixels, Point as GPoint, SharedString, Stateful, Window,
};
use serde_json::{json, Value};

use crate::engine::canvas::{Palette, Viewport};
use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;
use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The words
// ═══════════════════════════════════════════════════════════════════════════

/// The word for a property the selected layers disagree about.
///
/// The Inspector's own word, and figcraft's: a value and a nothing would leave
/// a panel free to invent a third thing at every row that faced a
/// disagreement.
pub const MIXED: &str = "Mixed";

/// The word for a property nobody has set.
///
/// figcraft's word, not Spool's: a property that is not there is "Not set",
/// which says that there is nothing to read rather than that the answer is
/// zero.
pub const NOT_SET: &str = "Not set";

/// The word for a layer the document no longer holds.
///
/// figcraft's word: a link to a layer that is gone is not "Not set" — the
/// interaction does point at something, and that something cannot be found.
pub const MISSING_LAYER: &str = "Missing layer";

/// What the save path does with a prototype interaction today.
///
/// The metadata can carry one — `lamine.yaml` is version 2 and every node
/// record has an `interactions:` list the engine reads — but the save path
/// writes the editor's own version 1 metadata and leaves a version 2 file
/// alone, so an interaction made or changed here stays in the editor's
/// document. Said where the change is made, rather than left for the user to
/// find out by saving.
pub const SAVE_PATH_NOTE: &str =
    "Interactions are not written back to lamine.yaml yet, so an interaction made or changed \
     here stays in the editor's document.";

/// What the source format does with a prototype flow today.
///
/// `lamine.yaml` has a `flow:` field on every node record, and the compiler
/// reports every record that carries one as unresolved: "a prototype flow
/// start has no compiled form yet". So the page holds no flows to show, and
/// the panel says that rather than pretending the list is empty by accident.
pub const FLOW_SOURCE_NOTE: &str =
    "lamine.yaml has a `flow:` field, but the compiler does not read it yet, so a flow made here \
     stays in the editor's document.";

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// A flow's starting point, as the panel shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowEntry {
    /// The flow's name.
    pub name: String,
    /// The top-level frame the flow starts at.
    pub start: NodeId,
    /// The flow's description, under its row.
    pub description: String,
}

/// One interaction of the selected layer, as the panel shows it.
///
/// Every field is folded across the selection on its own, so a layer that
/// agrees about the trigger and disagrees about the destination says so on the
/// destination's row rather than hiding the whole list.
#[derive(Clone, Debug, PartialEq)]
pub struct InteractionRow {
    /// The interaction's index in the layer's list.
    pub index: usize,
    /// The trigger, as the list shows it ("On click", "Key/Gamepad Space").
    pub trigger: Fold<String>,
    /// The actions, as the list shows them ("Navigate to Frame 2").
    pub summary: Fold<String>,
    /// The transition, as the editor shows it.
    pub transition: Fold<String>,
    /// The transition's duration, in milliseconds.
    pub duration_ms: Fold<u32>,
    /// The interaction the editor edits, in the engine's own type.
    ///
    /// The panel's own copy, taken when the model was read: the editor needs
    /// the action it is changing, and the action is the engine's type rather
    /// than a string the panel made up.
    pub interaction: Option<Interaction>,
}

/// A place an action can go.
#[derive(Clone, Debug, PartialEq)]
pub struct Destination {
    /// The layer.
    pub id: NodeId,
    /// Its name, as the picker shows it.
    pub name: String,
}

/// How the selected layers scroll.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrollModel {
    /// The layer is inside a frame: it has a scroll position.
    pub in_frame: bool,
    /// The layer is a frame: it has an overflow.
    pub is_frame: bool,
    /// The scroll position, across the selection.
    pub position: Fold<ScrollPosition>,
    /// The overflow, across the selection.
    pub overflow: Fold<Overflow>,
}

/// What the Prototype tab shows about the document and the selection.
#[derive(Clone, Debug, PartialEq)]
pub struct ProtoModel {
    /// The layers the model was read for.
    pub ids: Vec<NodeId>,
    /// The page the prototype lives on.
    pub page: NodeId,
    /// Whether anything is selected at all.
    ///
    /// The empty state is a different panel, not a panel with no rows: with
    /// nothing selected figcraft shows the page's flows and the prototype
    /// settings, and no layer's own properties.
    pub has_selection: bool,
    /// The page's flows, in the engine's order.
    pub flows: Vec<FlowEntry>,
    /// The flow that starts at the selected top-level frame, if there is one.
    pub flow: Option<FlowEntry>,
    /// The selected layer is a top-level frame, so it can start a flow.
    pub is_top_level_frame: bool,
    /// A top-level frame that does not start a flow yet.
    ///
    /// The frame the "add starting point" button adds: figcraft takes the
    /// first free frame, and says so when there is none.
    pub free_frame: Option<NodeId>,
    /// The number of interactions the selected layers hold, across the
    /// selection.
    pub count: Fold<usize>,
    /// The interactions themselves, one row per index.
    pub interactions: Vec<InteractionRow>,
    /// The document's variables: a condition prints its operands by name.
    pub variables: figcraft_doc::Variables,
    /// The layers an edit of an interaction applies to.
    ///
    /// The whole selection when every selected layer holds the same
    /// interactions, and just the layer the row is about otherwise —
    /// figcraft's rule, and the reason an edit cannot land on one layer and
    /// miss another.
    pub targets: Vec<NodeId>,
    /// The prototype's settings, as the page holds them.
    pub settings: PrototypeSettings,
    /// The places a "Navigate to" can go: the page's top-level frames, then
    /// its sections.
    pub destinations: Vec<Destination>,
    /// The places an "Open overlay" or a "Swap overlay" can go: the page's
    /// top-level frames.
    pub frames: Vec<Destination>,
    /// The places a "Change to" can go: the variants beside the layer's
    /// component.
    pub variants: Vec<Destination>,
    /// The layers a "Scroll to" can go: the selected layer's top-level frame's
    /// children.
    pub scroll_targets: Vec<Destination>,
    /// The selected layer's top-level frame.
    ///
    /// The frame a new interaction navigates away from, and the frame a
    /// "Scroll to" stays inside.
    pub own_frame: Option<NodeId>,
    /// The component the selected layer belongs to.
    ///
    /// The variant a "Change to" does *not* pick, so the default is a change
    /// rather than a no-op.
    pub own_component: Option<NodeId>,
    /// How the selected layers scroll.
    pub scroll: ScrollModel,
}

impl Default for ProtoModel {
    /// The model of nothing: no page, no selection, no prototype.
    ///
    /// The page's id is the engine's own zero, which is the id the engine
    /// gives a document that has no page yet — a state the editor is never
    /// in, but one a panel can be built in before the engine is attached.
    fn default() -> Self {
        Self {
            ids: Vec::new(),
            page: NodeId(0),
            has_selection: false,
            flows: Vec::new(),
            flow: None,
            is_top_level_frame: false,
            free_frame: None,
            count: Fold::Unset,
            interactions: Vec::new(),
            targets: Vec::new(),
            variables: figcraft_doc::Variables::default(),
            settings: PrototypeSettings::default(),
            destinations: Vec::new(),
            frames: Vec::new(),
            variants: Vec::new(),
            scroll_targets: Vec::new(),
            own_frame: None,
            own_component: None,
            scroll: ScrollModel::default(),
        }
    }
}

impl ProtoModel {
    /// The prototype's flows, interactions and settings, as the panel shows
    /// them.
    ///
    /// A layer the document does not hold is skipped rather than shown as an
    /// empty one, and a selection with nothing selected shows the page's flows
    /// and the prototype's settings and nothing else.
    pub fn read(doc: &Document, page: NodeId, selection: &[NodeId]) -> Self {
        let nodes: Vec<&Node> = selection.iter().filter_map(|id| doc.node(*id)).collect();
        let first = nodes.first().copied();
        let first_id = selection.first().copied();

        // The number of interactions, folded across the selection: two layers
        // with a different number of them cannot show one list, so this is the
        // one property that is folded as a whole.
        let count = Fold::from_iter(nodes.iter().map(|node| Some(node.interactions.len())));

        // The interactions themselves, one row per index, every field folded
        // on its own.
        let mut interactions = Vec::new();
        if let Fold::One(n) = &count {
            for index in 0..*n {
                let trigger = Fold::from_iter(nodes.iter().map(|node| {
                    node.interactions
                        .get(index)
                        .map(|interaction| trigger_summary(&interaction.trigger))
                }));
                let summary = Fold::from_iter(nodes.iter().map(|node| {
                    node.interactions
                        .get(index)
                        .map(|interaction| action_summaries(doc, &interaction.actions))
                }));
                let transition = Fold::from_iter(nodes.iter().map(|node| {
                    node.interactions
                        .get(index)
                        .map(|interaction| interaction.transition.label().to_owned())
                }));
                let duration_ms = Fold::from_iter(
                    nodes
                        .iter()
                        .map(|node| node.interactions.get(index).map(|it| it.duration_ms)),
                );
                let interaction = first.and_then(|node| node.interactions.get(index).cloned());
                interactions.push(InteractionRow {
                    index,
                    trigger,
                    summary,
                    transition,
                    duration_ms,
                    interaction,
                });
            }
        }

        // The layers an edit applies to: the whole selection when they all
        // hold the same interactions, and the one layer otherwise.
        let targets = match (first_id, first) {
            (Some(id), Some(node)) => {
                let same = selection.len() > 1
                    && selection.contains(&id)
                    && selection.iter().all(|other| {
                        doc.node(*other).map(|n| &n.interactions) == Some(&node.interactions)
                    });
                if same {
                    selection.to_vec()
                } else {
                    vec![id]
                }
            }
            _ => Vec::new(),
        };

        let flows = flows_of(doc, page);
        let is_top_level_frame = first_id.is_some_and(|id| doc.top_level_frame(id) == Some(id));
        let flow = first_id.and_then(|id| {
            flows
                .iter()
                .find(|flow| flow.start == id)
                .map(|flow| FlowEntry {
                    name: flow.name.clone(),
                    start: flow.start,
                    description: flow.description.clone(),
                })
        });
        let free_frame = doc
            .top_frames(page)
            .into_iter()
            .find(|frame| !flows.iter().any(|flow| flow.start == *frame));

        let frames: Vec<Destination> = doc
            .top_frames(page)
            .into_iter()
            .map(|id| Destination {
                id,
                name: name_of(doc, id),
            })
            .collect();
        let mut destinations = frames.clone();
        destinations.extend(doc.sections_in(page).into_iter().map(|id| Destination {
            id,
            name: name_of(doc, id),
        }));

        let own_frame = first_id.and_then(|id| doc.top_level_frame(id));
        let own_component =
            first_id.and_then(|id| figcraft_engine::components::owning_component(doc, id));
        let variants = first_id
            .map(|id| {
                variants_for(doc, id)
                    .into_iter()
                    .map(|id| Destination {
                        id,
                        name: name_of(doc, id),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let scroll_targets = own_frame
            .map(|frame| {
                doc.subtree(frame)
                    .into_iter()
                    .skip(1)
                    .take(400)
                    .filter(|id| Some(*id) != first_id)
                    .map(|id| Destination {
                        id,
                        name: name_of(doc, id),
                    })
                    .collect()
            })
            .unwrap_or_default();

        let node = first;
        let in_frame = node
            .and_then(|node| node.parent)
            .and_then(|parent| doc.node(parent))
            .is_some_and(|parent| parent.kind.is_frame_like());
        let is_frame = node.is_some_and(|node| node.kind.is_frame_like());
        let scroll = ScrollModel {
            in_frame,
            is_frame,
            position: Fold::from_iter(nodes.iter().map(|node| Some(node.scroll_position))),
            overflow: Fold::from_iter(nodes.iter().map(|node| Some(node.overflow))),
        };

        Self {
            ids: selection.to_vec(),
            page,
            has_selection: !selection.is_empty(),
            flows: flows
                .into_iter()
                .map(|flow| FlowEntry {
                    name: flow.name,
                    start: flow.start,
                    description: flow.description,
                })
                .collect(),
            flow,
            is_top_level_frame,
            free_frame,
            count,
            interactions,
            targets,
            variables: doc.variables.clone(),
            settings: settings_of(doc, page),
            destinations,
            frames,
            variants,
            scroll_targets,
            own_frame,
            own_component,
            scroll,
        }
    }

    /// The flow that starts at a frame, if the page has one there.
    pub fn flow_at(&self, start: NodeId) -> Option<&FlowEntry> {
        self.flows.iter().find(|flow| flow.start == start)
    }

    /// The action a new interaction starts with.
    ///
    /// figcraft's rule: a click navigates to the next frame, and a layer with
    /// nowhere to go goes back. A frame that is not the layer's own is
    /// preferred, so a layer in "Frame 1" does not navigate to itself.
    pub fn default_action(&self) -> Action {
        let dest = self
            .frames
            .iter()
            .map(|frame| frame.id)
            .find(|frame| Some(*frame) != self.own_frame)
            .or_else(|| self.frames.first().map(|frame| frame.id));
        match dest {
            Some(dest) => Action::Navigate {
                dest,
                preserve_scroll: false,
            },
            None => Action::Back,
        }
    }

    /// The action of the kind named `kind`, keeping the current one's settings
    /// where the kind has any.
    ///
    /// The engine's own action types, so the panel never spells an action
    /// itself.
    pub fn action_of(&self, kind: &str, current: &Option<Action>) -> Option<Action> {
        let frames: Vec<NodeId> = self.frames.iter().map(|frame| frame.id).collect();
        let current_dest = current
            .as_ref()
            .and_then(|action| action.dest())
            .filter(|dest| frames.contains(dest));
        let frame_dest = current_dest
            .or_else(|| {
                frames
                    .iter()
                    .copied()
                    .find(|frame| Some(*frame) != self.own_frame)
            })
            .or_else(|| frames.first().copied());
        match kind {
            "Navigate to" => Some(Action::Navigate {
                dest: frame_dest?,
                preserve_scroll: matches!(
                    current,
                    Some(Action::Navigate {
                        preserve_scroll: true,
                        ..
                    })
                ),
            }),
            "Back" => Some(Action::Back),
            "Scroll to" => Some(Action::ScrollTo {
                dest: self.scroll_targets.first().map(|target| target.id)?,
                offset: [0.0, 0.0],
            }),
            "Open link" => Some(Action::OpenUrl {
                url: String::new(),
                // figcraft's default: a link opens in a new tab.
                new_tab: true,
            }),
            "Open overlay" => Some(Action::OpenOverlay {
                dest: frame_dest?,
                position: OverlayPosition::Center,
                close_on_outside: true,
                background: None,
                offset: None,
                anchor: OverlayAnchor::Screen,
            }),
            "Swap overlay" => Some(Action::SwapOverlay { dest: frame_dest? }),
            "Close overlay" => Some(Action::CloseOverlay),
            "Change to" => Some(Action::ChangeTo {
                dest: self
                    .variants
                    .iter()
                    .map(|variant| variant.id)
                    .find(|variant| Some(*variant) != self.own_component)
                    .or_else(|| self.variants.first().map(|variant| variant.id))?,
            }),
            _ => None,
        }
    }

    /// The places the action at `index` can go.
    ///
    /// A "Navigate to" goes to a frame or a section, an overlay goes to a
    /// frame, a "Change to" goes to a variant and a "Scroll to" goes to a
    /// layer inside the frame.
    pub fn destinations_for(&self, action: &Action) -> &[Destination] {
        match action {
            Action::Navigate { .. } => &self.destinations,
            Action::OpenOverlay { .. } | Action::SwapOverlay { .. } => &self.frames,
            Action::ChangeTo { .. } => &self.variants,
            Action::ScrollTo { .. } => &self.scroll_targets,
            _ => &[],
        }
    }
}

/// The prototype's settings, as the page holds them.
fn settings_of(doc: &Document, page: NodeId) -> PrototypeSettings {
    match doc.node(page).map(|node| &node.kind) {
        Some(NodeKind::Page { prototype, .. }) => prototype.clone(),
        _ => PrototypeSettings::default(),
    }
}

/// The page's flows, in the engine's order.
fn flows_of(doc: &Document, page: NodeId) -> Vec<Flow> {
    match doc.node(page).map(|node| &node.kind) {
        Some(NodeKind::Page { flows, .. }) => flows.clone(),
        _ => Vec::new(),
    }
}

/// A layer's name, or figcraft's word for a layer the document no longer holds.
fn name_of(doc: &Document, id: NodeId) -> String {
    doc.node(id)
        .map(|node| node.name.clone())
        .unwrap_or_else(|| MISSING_LAYER.to_owned())
}

/// The places a "Change to" can pick: the variants next to the layer's
/// component.
fn variants_for(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let component = figcraft_engine::components::owning_component(doc, id).or_else(|| {
        match doc.node(id).map(|node| &node.kind) {
            Some(NodeKind::Instance { component, .. }) => Some(*component),
            _ => None,
        }
    });
    let set = component
        .and_then(|component| doc.node(component))
        .and_then(|component| component.parent)
        .filter(|parent| {
            doc.node(*parent)
                .is_some_and(|node| matches!(node.kind, NodeKind::ComponentSet { .. }))
        });
    match set.and_then(|set| doc.node(set)) {
        Some(set) => set.children.clone(),
        None => component.into_iter().collect(),
    }
}

// ── The words of an interaction ─────────────────────────────────────────────

/// The ten triggers, in the order the picker shows them.
///
/// figcraft's order, separators included: the gesture triggers, then the key
/// one, then the mouse ones, then the timed one.
pub const TRIGGERS: [&str; 10] = [
    "On click",
    "On drag",
    "While hovering",
    "While pressing",
    "Key/Gamepad",
    "Mouse enter",
    "Mouse leave",
    "Mouse down",
    "Mouse up",
    "After delay",
];

/// The trigger's own name, as the picker shows it.
pub fn trigger_kind(trigger: &Trigger) -> &'static str {
    match trigger {
        Trigger::OnClick => "On click",
        Trigger::OnDrag => "On drag",
        Trigger::OnHover => "While hovering",
        Trigger::OnPress => "While pressing",
        Trigger::KeyPress { .. } | Trigger::KeyRelease { .. } => "Key/Gamepad",
        Trigger::MouseEnter => "Mouse enter",
        Trigger::MouseLeave => "Mouse leave",
        Trigger::MouseDown => "Mouse down",
        Trigger::MouseUp => "Mouse up",
        Trigger::AfterDelay { .. } => "After delay",
        Trigger::AfterVideoEnds => "After video ends",
        Trigger::VideoTime { .. } => "Video reaches a time",
    }
}

/// The trigger of the kind named `kind`, keeping what the old one had where
/// the kind allows it.
///
/// A key trigger keeps its key and a timed one keeps its delay; every other
/// kind starts from nothing.
pub fn trigger_of(kind: &str, current: &Trigger) -> Trigger {
    match kind {
        "On drag" => Trigger::OnDrag,
        "While hovering" => Trigger::OnHover,
        "While pressing" => Trigger::OnPress,
        "Key/Gamepad" => match current {
            // A press and a release are both the key trigger: switching to
            // the kind again keeps which of the two it is.
            Trigger::KeyPress { .. } | Trigger::KeyRelease { .. } => current.clone(),
            _ => Trigger::KeyPress { key: String::new() },
        },
        "Mouse enter" => Trigger::MouseEnter,
        "Mouse leave" => Trigger::MouseLeave,
        "Mouse down" => Trigger::MouseDown,
        "Mouse up" => Trigger::MouseUp,
        "After delay" => match current {
            Trigger::AfterDelay { ms } => Trigger::AfterDelay { ms: *ms },
            _ => Trigger::AfterDelay { ms: 800 },
        },
        _ => Trigger::OnClick,
    }
}

/// The trigger as the list shows it ("Key/Gamepad Space", "After delay
/// 800ms").
pub fn trigger_summary(trigger: &Trigger) -> String {
    match trigger {
        Trigger::KeyPress { key } if key.is_empty() => "Key/Gamepad".to_owned(),
        // A controller button names itself ("Gamepad A").
        Trigger::KeyPress { key } if figcraft_doc::proto::is_gamepad_button(key) => key.clone(),
        Trigger::KeyPress { key } => format!("Key/Gamepad {key}"),
        Trigger::KeyRelease { key } if key.is_empty() => "Key/Gamepad release".to_owned(),
        Trigger::KeyRelease { key } if figcraft_doc::proto::is_gamepad_button(key) => {
            format!("{key} release")
        }
        Trigger::KeyRelease { key } => format!("Key/Gamepad release {key}"),
        Trigger::AfterDelay { ms } => format!("After delay {ms}ms"),
        Trigger::VideoTime { secs } => format!("Video reaches {secs}s"),
        other => trigger_kind(other).to_owned(),
    }
}

/// The engine's own spelling of a key press: its modifiers, then the key.
///
/// The key is [`figcraft_engine::keymap::normalize`]'s canonical name, so
/// GPUI's `"left"` and the engine's `"ArrowLeft"` are one key, and the
/// modifiers are [`KeyMods::combo`]'s order (`Ctrl+Alt+Shift+Cmd`), the
/// spelling a key trigger stores and [`KeyMods::split`] reads back.
fn key_spec(key: &str, modifiers: gpui::Modifiers) -> String {
    // GPUI names keys its own way ("left", "enter", "a"); figcraft's parser
    // knows the engine's ("ArrowLeft", "Enter", "A").
    let name = crate::engine::keymap::figcraft_key(key);
    let name = if name.chars().count() == 1 {
        name.to_uppercase()
    } else {
        name.into_owned()
    };
    let (name, shifted) = figcraft_engine::keymap::normalize(&name).unwrap_or((&name, false));
    KeyMods {
        ctrl: modifiers.control,
        alt: modifiers.alt,
        shift: modifiers.shift || shifted,
        cmd: modifiers.platform,
    }
    .combo(name)
}

/// The eight transitions, in the order the picker shows them.
pub const TRANSITIONS: [&str; 8] = [
    "Instant",
    "Dissolve",
    "Smart animate",
    "Move in",
    "Move out",
    "Push",
    "Slide in",
    "Slide out",
];

/// The transition of the kind named `kind`, keeping the old one's direction
/// where the kind has one.
pub fn transition_of(kind: &str, current: Transition) -> Transition {
    let direction = current.direction().unwrap_or_default();
    match kind {
        "Dissolve" => Transition::Dissolve,
        "Smart animate" => Transition::SmartAnimate,
        "Move in" => Transition::MoveIn { direction },
        "Move out" => Transition::MoveOut { direction },
        "Push" => Transition::Push { direction },
        "Slide in" => Transition::SlideIn { direction },
        "Slide out" => Transition::SlideOut { direction },
        _ => Transition::Instant,
    }
}

/// The one-line summary of one action ("Navigate to Frame 2").
pub fn action_summary(doc: &Document, action: &Action) -> String {
    let vars = &doc.variables;
    match action {
        Action::OpenUrl { url, .. } if !url.is_empty() => format!("Open link {url}"),
        Action::SetVariable { variable, expr, .. } => {
            let name = vars
                .get(variable)
                .map_or(variable.as_str(), |variable| variable.name.as_str());
            match expr {
                Some(expr) => format!("Set {name} to {}", expr.display(vars)),
                None => format!("Set variable {name}"),
            }
        }
        Action::SetVariableMode { collection, mode } => {
            let found = vars.collection(collection);
            let name = found
                .map(|found| found.name.clone())
                .unwrap_or_else(|| collection.clone());
            let mode = found
                .and_then(|found| found.modes.iter().find(|m| &m.id == mode))
                .map_or(mode.as_str(), |m| m.name.as_str());
            format!("Set {name} to {mode}")
        }
        Action::Conditional { blocks } => {
            match blocks.first().and_then(|block| block.condition.as_ref()) {
                Some(condition) => format!("If {}", condition.display(vars)),
                None => action.label().to_owned(),
            }
        }
        other => match other.dest() {
            Some(dest) => format!("{} {}", other.label(), name_of(doc, dest)),
            None => other.label().to_owned(),
        },
    }
}

/// The summaries of an interaction's actions, joined the way figcraft joins
/// them.
fn action_summaries(doc: &Document, actions: &[Action]) -> String {
    actions
        .iter()
        .map(|action| action_summary(doc, action))
        .collect::<Vec<_>>()
        .join(", ")
}

// ── The words of a condition ────────────────────────────────────────────────

/// The operators the condition builder offers: the comparisons, then the two
/// that join two conditions.
///
/// The engine's own operators, in the reference's order. `not` and the
/// arithmetic ones are left out because the builder is one variable, one
/// operator and one value: `not` takes a single operand, and arithmetic makes
/// a condition that is not true or false.
pub const CONDITION_OPS: [ExprOp; 8] = [
    ExprOp::Equals,
    ExprOp::NotEqual,
    ExprOp::Less,
    ExprOp::LessOrEqual,
    ExprOp::Greater,
    ExprOp::GreaterOrEqual,
    ExprOp::And,
    ExprOp::Or,
];

/// A condition the builder edits: a variable, an operator, and a value.
#[derive(Clone, Debug, PartialEq)]
pub struct ConditionDraft {
    /// The variable tested.
    pub variable: String,
    /// The operator.
    pub op: ExprOp,
    /// What it compares with.
    pub value: VariableValue,
}

impl ConditionDraft {
    /// The condition as an expression: `variable op value`.
    pub fn expr(&self) -> Expr {
        Expr::op(
            self.op,
            vec![
                Expr::var(self.variable.clone()),
                Expr::Value(self.value.clone()),
            ],
        )
    }
}

/// The kind of a literal the value field can edit, if it can.
///
/// An easing is picked rather than typed, and an alias or a colour calculation
/// is not a literal, so none of them is one the field reads back.
pub fn literal_kind(value: &VariableValue) -> Option<VariableType> {
    match value {
        VariableValue::Color(_) => Some(VariableType::Color),
        VariableValue::Number(_) => Some(VariableType::Number),
        VariableValue::String(_) => Some(VariableType::String),
        VariableValue::Boolean(_) => Some(VariableType::Boolean),
        VariableValue::Easing(_)
        | VariableValue::Alias(_)
        | VariableValue::ColorAlpha { .. }
        | VariableValue::ColorMix { .. } => None,
    }
}

/// `condition` as the builder's pieces, when it is one variable compared with
/// one literal by one of [`CONDITION_OPS`].
///
/// Anything else (`not done`, `a and b` with a nested operand, a comparison
/// with another variable, a sum) is not what the builder composes, and stays
/// in the text field.
pub fn condition_draft(condition: &Expr) -> Option<ConditionDraft> {
    let Expr::Op { op, args } = condition else {
        return None;
    };
    if !CONDITION_OPS.contains(op) {
        return None;
    }
    let [Expr::Value(VariableValue::Alias(variable)), Expr::Value(value)] = args.as_slice() else {
        return None;
    };
    literal_kind(value)?;
    Some(ConditionDraft {
        variable: variable.clone(),
        op: *op,
        value: value.clone(),
    })
}

/// The scroll positions, in the order the picker shows them.
pub const SCROLL_POSITIONS: [(&str, ScrollPosition); 3] = [
    ("Scroll with parent", ScrollPosition::Scrolls),
    ("Fixed", ScrollPosition::Fixed),
    ("Sticky", ScrollPosition::Sticky),
];

/// The overflows, in the order the picker shows them.
pub const OVERFLOWS: [(&str, Overflow); 4] = [
    ("No scrolling", Overflow::None),
    ("Horizontal", Overflow::Horizontal),
    ("Vertical", Overflow::Vertical),
    ("Both directions", Overflow::Both),
];

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// Which scroll property a change is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollProp {
    /// The layer's scroll position.
    Position,
    /// The frame's overflow.
    Overflow,
}

/// The value of a scroll property.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollSetting {
    /// A scroll position.
    Position(ScrollPosition),
    /// An overflow.
    Overflow(Overflow),
}

/// A change to the prototype's settings.
///
/// Every field is optional, because a change names the one thing it changes:
/// the engine's `proto.settings` takes the settings one at a time and leaves
/// the rest alone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingsEdit {
    /// The device the prototype is presented on.
    pub device: Option<String>,
    /// The prototype's background.
    pub background: Option<Color>,
    /// Which way the device is held.
    pub rotation: Option<DeviceRotation>,
    /// The device's colour, by name.
    pub color: Option<String>,
    /// The custom screen's width, in points.
    pub width: Option<f64>,
    /// The custom screen's height, in points.
    pub height: Option<f64>,
    /// Whether the presented frame is resized to the screen.
    pub responsive: Option<bool>,
}

/// A change the Prototype tab can ask for.
///
/// One variant per thing the tab can change, so a change the engine has no
/// command for cannot be written down as though it had one.
#[derive(Clone, Debug, PartialEq)]
pub enum ProtoAction {
    /// Add an interaction.
    AddInteraction {
        /// The layers it is added to.
        ids: Vec<NodeId>,
        /// The trigger that starts it.
        trigger: Trigger,
        /// What it does.
        action: Action,
    },
    /// Remove one interaction.
    RemoveInteraction {
        /// The layers it is removed from.
        ids: Vec<NodeId>,
        /// Its index.
        index: usize,
    },
    /// Remove every interaction from a set of layers.
    ClearInteractions {
        /// The layers they are removed from.
        ids: Vec<NodeId>,
    },
    /// Replace every interaction on a set of layers with one.
    ///
    /// figcraft's answer to a selection that disagrees: one click, and one
    /// undo step. The engine's `command.batch` is what makes it one step.
    ReplaceInteractions {
        /// The layers they are replaced on.
        ids: Vec<NodeId>,
        /// The trigger the new interaction has.
        trigger: Trigger,
        /// What it does.
        action: Action,
    },
    /// Change one interaction.
    PatchInteraction {
        /// The layers it is changed on.
        ids: Vec<NodeId>,
        /// Its index.
        index: usize,
        /// The fields to change, in the engine's own spelling.
        patch: Value,
    },
    /// Replace one action of an interaction.
    ///
    /// The interaction is addressed by index and the action by its path in
    /// it: `[i]` is action `i`, and `[i, block, j]` will be action `j` of a
    /// conditional block once conditionals are edited here too.
    SetAction {
        /// The layers it is changed on.
        ids: Vec<NodeId>,
        /// The interaction's index.
        index: usize,
        /// The action's path in the interaction.
        path: Vec<usize>,
        /// The action to put there.
        action: Action,
    },
    /// Add an if / else if / else block to a conditional action.
    AddBlock {
        /// The layers it is changed on.
        ids: Vec<NodeId>,
        /// The interaction's index.
        index: usize,
        /// The conditional action's path in the interaction.
        path: Vec<usize>,
        /// Whether it is the else block (else an else if, before it).
        else_block: bool,
    },
    /// Remove one of a conditional action's blocks.
    RemoveBlock {
        /// The layers it is changed on.
        ids: Vec<NodeId>,
        /// The interaction's index.
        index: usize,
        /// The conditional action's path in the interaction.
        path: Vec<usize>,
        /// The block's index.
        block: usize,
    },
    /// Set one conditional block's condition from its text.
    SetCondition {
        /// The layers it is changed on.
        ids: Vec<NodeId>,
        /// The interaction's index.
        index: usize,
        /// The conditional action's path in the interaction.
        path: Vec<usize>,
        /// The block's index.
        block: usize,
        /// The expression, e.g. `count >= 3`.
        expression: String,
    },
    /// Set one conditional block's condition from the builder's expression.
    SetConditionExpr {
        /// The layers it is changed on.
        ids: Vec<NodeId>,
        /// The interaction's index.
        index: usize,
        /// The conditional action's path in the interaction.
        path: Vec<usize>,
        /// The block's index.
        block: usize,
        /// The condition, composed from a variable, an operator and a value.
        condition: Expr,
    },
    /// Add an action to an interaction's list.
    AddAction {
        /// The layers it is changed on.
        ids: Vec<NodeId>,
        /// The interaction's index.
        index: usize,
        /// Where it goes: `[i]` is the top-level list at `i`, `[i, block, j]` a
        /// conditional block's.
        path: Vec<usize>,
        /// The action to add.
        action: Action,
    },
    /// Set an action from the engine's own JSON, for the actions the typed enum cannot
    /// spell - a set-variable expression is text the engine reads.
    SetActionJson {
        /// The layers it is changed on.
        ids: Vec<NodeId>,
        /// The interaction's index.
        index: usize,
        /// The action's path in the interaction.
        path: Vec<usize>,
        /// The action, as `proto.interaction.add` reads it.
        action: Value,
    },
    /// Take one action out of an interaction's list.
    RemoveAction {
        /// The layers it is changed on.
        ids: Vec<NodeId>,
        /// The interaction's index.
        index: usize,
        /// The action's path in the interaction.
        path: Vec<usize>,
    },
    /// Move one action to another place in its list.
    MoveAction {
        /// The layers it is changed on.
        ids: Vec<NodeId>,
        /// The interaction's index.
        index: usize,
        /// The action's path in the interaction.
        path: Vec<usize>,
        /// Its new index in the same list.
        to: usize,
    },
    /// Add a flow starting point.
    AddFlow {
        /// The top-level frame the flow starts at.
        start: NodeId,
    },
    /// Rename a flow, or change its description.
    RenameFlow {
        /// The frame the flow starts at.
        start: NodeId,
        /// Its new name.
        name: Option<String>,
        /// Its new description.
        description: Option<String>,
    },
    /// Remove a flow starting point.
    RemoveFlow {
        /// The frame the flow starts at.
        start: NodeId,
    },
    /// Change the prototype's settings.
    Settings {
        /// What to change.
        edit: SettingsEdit,
    },
    /// Open the prototype preview.
    Preview {
        /// The frame to preview, when it is not the default.
        start: Option<NodeId>,
    },
    /// Present the prototype.
    Present {
        /// The frame to present, when it is not the default.
        start: Option<NodeId>,
    },
    /// Change how a layer scrolls.
    Scroll {
        /// The layers to change.
        ids: Vec<NodeId>,
        /// Which property.
        prop: ScrollProp,
        /// What to set it to.
        value: ScrollSetting,
    },
}

impl ProtoAction {
    /// The engine's command id and parameters for this change.
    ///
    /// The engine's own spellings, so a change made from the panel is the
    /// same change the CLI, the keymap and an agent would make.
    pub fn command(&self) -> (String, Value) {
        match self {
            Self::AddInteraction {
                ids,
                trigger,
                action,
            } => (
                "proto.interaction.add".to_owned(),
                json!({
                    "ids": ids,
                    "trigger": serde_json::to_value(trigger).unwrap_or(Value::Null),
                    "action": serde_json::to_value(action).unwrap_or(Value::Null),
                }),
            ),
            Self::RemoveInteraction { ids, index } => (
                "proto.interaction.remove".to_owned(),
                json!({ "ids": ids, "index": index }),
            ),
            Self::ClearInteractions { ids } => {
                ("proto.interaction.clear".to_owned(), json!({ "ids": ids }))
            }
            Self::ReplaceInteractions {
                ids,
                trigger,
                action,
            } => (
                "command.batch".to_owned(),
                json!({
                    "label": "Replace interactions",
                    "commands": [
                        {
                            "command": "proto.interaction.clear",
                            "params": { "ids": ids },
                        },
                        {
                            "command": "proto.interaction.add",
                            "params": {
                                "ids": ids,
                                "trigger": serde_json::to_value(trigger).unwrap_or(Value::Null),
                                "action": serde_json::to_value(action).unwrap_or(Value::Null),
                            },
                        },
                    ],
                }),
            ),
            Self::PatchInteraction { ids, index, patch } => {
                let mut params = json!({ "ids": ids, "index": index });
                if let (Some(object), Some(fields)) = (params.as_object_mut(), patch.as_object()) {
                    for (key, value) in fields {
                        object.insert(key.clone(), value.clone());
                    }
                }
                ("proto.interaction.set".to_owned(), params)
            }
            Self::SetAction {
                ids,
                index,
                path,
                action,
            } => (
                "proto.action.set".to_owned(),
                json!({
                    "ids": ids,
                    "index": index,
                    "path": path,
                    "action": serde_json::to_value(action).unwrap_or(Value::Null),
                }),
            ),
            Self::AddBlock {
                ids,
                index,
                path,
                else_block,
            } => {
                let mut params = json!({ "ids": ids, "index": index, "path": path });
                if *else_block {
                    params["else"] = json!(true);
                }
                ("proto.conditional.addBlock".to_owned(), params)
            }
            Self::RemoveBlock {
                ids,
                index,
                path,
                block,
            } => (
                "proto.conditional.removeBlock".to_owned(),
                json!({ "ids": ids, "index": index, "path": path, "block": block }),
            ),
            Self::SetCondition {
                ids,
                index,
                path,
                block,
                expression,
            } => (
                "proto.conditional.setCondition".to_owned(),
                json!({
                    "ids": ids,
                    "index": index,
                    "path": path,
                    "block": block,
                    "expression": expression,
                }),
            ),
            Self::SetConditionExpr {
                ids,
                index,
                path,
                block,
                condition,
            } => (
                "proto.conditional.setCondition".to_owned(),
                json!({
                    "ids": ids,
                    "index": index,
                    "path": path,
                    "block": block,
                    "condition": serde_json::to_value(condition).unwrap_or(Value::Null),
                }),
            ),
            Self::AddAction {
                ids,
                index,
                path,
                action,
            } => (
                "proto.action.add".to_owned(),
                json!({
                    "ids": ids,
                    "index": index,
                    "path": path,
                    "action": serde_json::to_value(action).unwrap_or(Value::Null),
                }),
            ),
            Self::SetActionJson {
                ids,
                index,
                path,
                action,
            } => (
                "proto.action.set".to_owned(),
                json!({ "ids": ids, "index": index, "path": path, "action": action }),
            ),
            Self::RemoveAction { ids, index, path } => (
                "proto.action.remove".to_owned(),
                json!({ "ids": ids, "index": index, "path": path }),
            ),
            Self::MoveAction {
                ids,
                index,
                path,
                to,
            } => (
                "proto.action.move".to_owned(),
                json!({ "ids": ids, "index": index, "path": path, "to": to }),
            ),
            Self::AddFlow { start } => ("proto.flow.add".to_owned(), json!({ "start": start })),
            Self::RenameFlow {
                start,
                name,
                description,
            } => {
                let mut params = json!({ "start": start });
                if let Some(name) = name {
                    params["name"] = json!(name);
                }
                if let Some(description) = description {
                    params["description"] = json!(description);
                }
                ("proto.flow.rename".to_owned(), params)
            }
            Self::RemoveFlow { start } => {
                ("proto.flow.remove".to_owned(), json!({ "start": start }))
            }
            Self::Settings { edit } => {
                let mut params = json!({});
                if let Some(device) = &edit.device {
                    params["device"] = json!(device);
                }
                if let Some(background) = edit.background {
                    params["background"] = json!(background.to_css_hex());
                }
                if let Some(rotation) = edit.rotation {
                    params["rotation"] = json!(match rotation {
                        DeviceRotation::Portrait => "portrait",
                        DeviceRotation::Landscape => "landscape",
                    });
                }
                if let Some(color) = &edit.color {
                    params["color"] = json!(color);
                }
                if let Some(width) = edit.width {
                    params["width"] = json!(width);
                }
                if let Some(height) = edit.height {
                    params["height"] = json!(height);
                }
                if let Some(responsive) = edit.responsive {
                    params["responsive"] = json!(responsive);
                }
                ("proto.settings".to_owned(), params)
            }
            Self::Preview { start } => {
                let mut params = json!({});
                if let Some(start) = start {
                    params["start"] = json!(start);
                }
                ("proto.preview".to_owned(), params)
            }
            Self::Present { start } => {
                let mut params = json!({});
                if let Some(start) = start {
                    params["start"] = json!(start);
                }
                ("proto.present".to_owned(), params)
            }
            Self::Scroll { ids, prop, value } => {
                let (key, spelling) = match (prop, value) {
                    (ScrollProp::Position, ScrollSetting::Position(position)) => {
                        ("scrollPosition", scroll_position_spelling(*position))
                    }
                    (ScrollProp::Overflow, ScrollSetting::Overflow(overflow)) => {
                        ("overflow", overflow_spelling(*overflow))
                    }
                    // A property and a value of the other kind cannot be
                    // spelled: the engine would refuse it, so nothing is sent.
                    _ => ("", ""),
                };
                (
                    "node.set".to_owned(),
                    json!({ "ids": ids, "props": { key: spelling } }),
                )
            }
        }
    }
}

/// The engine's spelling of a scroll position.
fn scroll_position_spelling(position: ScrollPosition) -> &'static str {
    match position {
        ScrollPosition::Scrolls => "scrolls",
        ScrollPosition::Fixed => "fixed",
        ScrollPosition::Sticky => "sticky",
    }
}

/// The engine's spelling of an overflow.
fn overflow_spelling(overflow: Overflow) -> &'static str {
    match overflow {
        Overflow::None => "none",
        Overflow::Horizontal => "horizontal",
        Overflow::Vertical => "vertical",
        Overflow::Both => "both",
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel's own state
// ═══════════════════════════════════════════════════════════════════════════

/// An action of an interaction, addressed the way an edit addresses it.
///
/// The interaction's index and the action's whole path in it: `[i]` is action
/// `i` of the top-level list, and `[i, block, j]` is action `j` of the
/// conditional block `block` of action `i`. Two nested actions can share their
/// last index and are still two actions, so a menu that names one is keyed by
/// the path and not by the index in its block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionAt {
    /// The interaction's index.
    pub index: usize,
    /// The action's path in the interaction.
    pub path: Vec<usize>,
}

/// One conditional block's condition, addressed the way an edit addresses it.
///
/// The interaction's index, the conditional action's path in it, and the
/// block's index: a conditional inside a conditional has two blocks called 0,
/// and the path tells them apart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConditionAt {
    /// The interaction's index.
    pub index: usize,
    /// The conditional action's path in the interaction.
    pub path: Vec<usize>,
    /// The block's index.
    pub block: usize,
}

/// Which menu of the panel is open.
///
/// Not `Copy`: a menu that names an action carries the action's path, and a
/// path is a `Vec`. It stays `Clone`, and the few sites that need the menu
/// twice clone it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProtoMenu {
    /// The device picker.
    Device,
    /// The device's colours.
    DeviceColor,
    /// The trigger picker of one interaction.
    Trigger(usize),
    /// The action picker of one action of an interaction.
    ActionKind(ActionAt),
    /// The kind picker for a new action of one interaction.
    ///
    /// The path is the panel's `add_path`, set when the button opens it: the
    /// button is drawn once per place a new action can go, and the place is
    /// not part of the menu's identity.
    AddAction { index: usize },
    /// The destination picker of one action of an interaction.
    Destination(ActionAt),
    /// The overlay position picker of one action of an interaction.
    OverlayPosition(ActionAt),
    /// The overlay anchor picker of one action of an interaction.
    OverlayAnchor(ActionAt),
    /// The collection picker of one set-variable-mode action.
    Collection(ActionAt),
    /// The mode picker of one set-variable-mode action.
    Mode(ActionAt),
    /// The variable picker of one set-variable action.
    Variable(ActionAt),
    /// The variable picker of one conditional block's condition.
    ConditionVariable(ConditionAt),
    /// The operator picker of one conditional block's condition.
    ConditionOp(ConditionAt),
    /// The transition picker of one interaction.
    Transition(usize),
    /// The easing picker of one interaction.
    Easing(usize),
    /// The controller buttons of one interaction's key trigger.
    Gamepad(usize),
    /// The scroll position picker.
    ScrollPosition,
    /// The overflow picker.
    Overflow,
}

/// A path as a debug selector spells it: its indices, joined by dashes.
///
/// A top-level action's path is one index, so its selector is the one it had
/// when a menu named only the local index; a nested action's is the whole way
/// in (`0-0-1`), so two actions at the same local index in different blocks
/// are two selectors.
fn path_slug(path: &[usize]) -> String {
    path.iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join("-")
}

/// Which field is being typed into.
///
/// Not `Eq`: a scroll offset is a pair of floats, and half a pair is kept in
/// the field so the other half survives the edit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProtoField {
    /// A flow's name.
    FlowName(NodeId),
    /// A flow's description.
    FlowDescription(NodeId),
    /// An interaction's link, and whether it opens in a new tab.
    ///
    /// Both live in one action, and the command replaces the action whole: a
    /// patch without `new_tab` would put the engine's default back (`newTab` is only an alias
    /// the engine reads).
    Url {
        /// The interaction's index.
        index: usize,
        /// The action's index in the interaction.
        action: usize,
        /// Whether the link opens in a new tab.
        new_tab: bool,
    },
    /// The prototype's background, as hex.
    Background,
    /// An interaction's duration, in milliseconds.
    Duration(usize),
    /// A trigger's delay, in milliseconds.
    Delay(usize),
    /// A key trigger's key.
    Key(usize),
    /// The custom device's width, in points.
    DeviceWidth,
    /// The custom device's height, in points.
    DeviceHeight,
    /// An interaction's scroll offset, on one axis.
    ///
    /// The destination and the other axis come along because the command
    /// replaces the action whole: a patch with only this axis would lose them.
    ScrollOffset {
        /// The interaction's index.
        index: usize,
        /// The action's index in the interaction.
        action: usize,
        /// The layer the action scrolls to.
        dest: NodeId,
        /// The action's offset on both axes.
        offset: [f64; 2],
        /// Which axis: 0 is X, 1 is Y.
        axis: usize,
    },
    /// One number of a custom easing.
    EasingNumber {
        /// The interaction's index.
        index: usize,
        /// The easing being edited.
        easing: Easing,
        /// Which number: the four bezier ones, or mass, stiffness and damping.
        part: usize,
    },
    /// A set-variable action's expression, as text the engine reads.
    SetVariableExpression {
        /// The interaction's index.
        index: usize,
        /// The action's index in the interaction.
        action: usize,
    },
    /// A set-variable action's value, as text, read by the variable's kind.
    SetVariableValue {
        /// The interaction's index.
        index: usize,
        /// The action's index in the interaction.
        action: usize,
        /// The variable's kind, which says what the text means.
        kind: figcraft_doc::VariableType,
    },
    /// One conditional block's condition, as text.
    Condition {
        /// The interaction's index.
        index: usize,
        /// The action's index in the interaction.
        action: usize,
        /// The block's index.
        block: usize,
    },
    /// A condition builder's value, as text, read by the variable's kind.
    ConditionValue {
        /// The interaction's index.
        index: usize,
        /// The action's index in the interaction.
        action: usize,
        /// The block's index.
        block: usize,
        /// The operator the value is compared with.
        op: ExprOp,
        /// The variable's kind, which says what the text means.
        kind: VariableType,
    },
    /// An overlay's background colour: its hex, or its alpha.
    ///
    /// The action's parts come along because the command replaces it whole.
    OverlayBackground {
        /// The interaction's index.
        index: usize,
        /// The action's index in the interaction.
        action: usize,
        /// The layer the overlay shows.
        dest: NodeId,
        /// Where on its anchor it sits.
        position: OverlayPosition,
        /// Whether an outside click closes it.
        close_on_outside: bool,
        /// What it hangs off.
        anchor: OverlayAnchor,
        /// The action's manual offset.
        offset: Option<[f64; 2]>,
        /// The colour as it stands.
        background: figcraft_doc::color::Color,
        /// Whether the text is the alpha percentage, not the hex.
        alpha: bool,
    },
    /// An overlay's manual offset, on one axis.
    ///
    /// The action's parts come along because the command replaces it whole.
    OverlayOffset {
        /// The interaction's index.
        index: usize,
        /// The action's index in the interaction.
        action: usize,
        /// The layer the overlay shows.
        dest: NodeId,
        /// Where on its anchor it sits.
        position: OverlayPosition,
        /// Whether an outside click closes it.
        close_on_outside: bool,
        /// The colour behind it.
        background: Option<figcraft_doc::color::Color>,
        /// What it hangs off.
        anchor: OverlayAnchor,
        /// The action's offset on both axes.
        offset: [f64; 2],
        /// Which axis: 0 is X, 1 is Y.
        axis: usize,
    },
}

/// The menu of the controller buttons a key trigger can name.
pub const GAMEPAD_BUTTONS: [&str; 17] = figcraft_doc::proto::GAMEPAD_BUTTONS;

/// What each controller calls a button, in [`GAMEPAD_BUTTONS`]' order: Xbox,
/// PlayStation, Switch.
///
/// The engine names a button by its place on a standard controller, which is
/// Xbox's naming ("Gamepad A"), so a menu row shows that name and then what
/// the other two consoles call the same place (figcraft's `GAMEPAD_NAMES` is
/// the PlayStation and Switch half). The table is data rather than a `match`
/// because it is a mapping, not a decision: a button missing its names is a
/// compile error here, and the test beside it holds every column to the
/// reference.
const GAMEPAD_BUTTON_NAMES: [(&str, &str, &str); GAMEPAD_BUTTONS.len()] = [
    ("A", "✕", "B"),
    ("B", "○", "A"),
    ("X", "□", "Y"),
    ("Y", "△", "X"),
    ("LB", "L1", "L"),
    ("RB", "R1", "R"),
    ("LT", "L2", "ZL"),
    ("RT", "R2", "ZR"),
    ("View", "Share", "−"),
    ("Menu", "Options", "+"),
    ("LS", "L3", "LS"),
    ("RS", "R3", "RS"),
    ("Up", "Up", "Up"),
    ("Down", "Down", "Down"),
    ("Left", "Left", "Left"),
    ("Right", "Right", "Right"),
    ("Home", "PS", "Home"),
];

/// The text being typed into one field.
#[derive(Clone, Debug, PartialEq)]
pub struct ProtoDraft {
    /// Which field.
    pub field: ProtoField,
    /// What has been typed.
    pub text: String,
    /// Whether the text is selected, so the first key replaces it.
    pub select_all: bool,
    /// The layers the edit applies to.
    ///
    /// Taken when the field is opened, because a commit is a command and a
    /// command names its layers: the selection at the moment of the edit.
    pub ids: Vec<NodeId>,
    /// The interaction the edit applies to, when it is one.
    pub index: Option<usize>,
    /// The action's whole path in the interaction, when it is nested.
    ///
    /// Empty means the field's own action: a top-level action is addressed by
    /// its index, and an action inside a conditional block by the whole way in
    /// (`[outer, block, inner]`).
    pub path: Vec<usize>,
    /// The interaction's trigger, when the edit is about the trigger.
    ///
    /// The engine's own type, so the panel never spells a trigger itself: a
    /// timed trigger's delay lives in the trigger, and a mouse trigger's
    /// delay lives beside it.
    pub trigger: Option<Trigger>,
    /// The variable a value field edits, when the field is one.
    pub variable: Option<String>,
}

/// The path an action edit addresses: the draft's own when it names one, and
/// the field's action at the top level otherwise.
fn action_path(path: &[usize], action: usize) -> Vec<usize> {
    if path.is_empty() {
        vec![action]
    } else {
        path.to_vec()
    }
}

/// The panel's own state.
///
/// Presentation only: never in the document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProtoPanelState {
    /// Which menu is open, if any.
    pub open: Option<ProtoMenu>,
    /// Where the open kind menu inserts: `[i]` at the end of the top level, or a
    /// conditional block's path.
    pub add_path: Vec<usize>,
    /// The text being typed, if any.
    pub draft: Option<ProtoDraft>,
    /// The interaction whose editor is open, if any: the layer it belongs to
    /// and its index.
    ///
    /// The layer is part of it because the editor is about one layer's
    /// interaction: when the selection moves to another layer, the editor
    /// closes rather than showing that layer's interaction of the same index.
    pub editing: Option<(NodeId, usize)>,
    /// When the easing curve preview of an interaction started playing, and for which.
    pub curve: Option<(usize, std::time::Instant)>,
    /// The layers the open interaction editor is for: what a Delete removes it from.
    pub editing_ids: Vec<NodeId>,
}

impl ProtoPanelState {
    /// The state a panel starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the panel is part-way through something.
    ///
    /// Read-only, and kept in step with [`Self::cancel`]: the editor's Escape
    /// ladder reads this to decide which rung is on top, and only then asks
    /// the panel to act on it.
    pub fn is_busy(&self) -> bool {
        self.draft.is_some() || self.editing.is_some()
    }

    /// Give up whatever the panel was part-way through.
    ///
    /// Returns whether anything was given up, so the ladder knows the key was
    /// consumed.
    pub fn cancel(&mut self) -> bool {
        let was_editing = self.editing.take().is_some();
        let was_typing = self.draft.take().is_some();
        self.open = None;
        was_editing || was_typing
    }

    /// The removal of the interaction whose editor is open, if one is and no
    /// field has the keyboard: what Delete does, as in the reference.
    pub fn remove_open_interaction(&mut self) -> Option<ProtoAction> {
        if self.draft.is_some() {
            return None;
        }
        let (_, index) = self.editing.take()?;
        let ids = std::mem::take(&mut self.editing_ids);
        self.open = None;
        Some(ProtoAction::RemoveInteraction { ids, index })
    }

    /// Whether a key capture is open: the next key press, with its
    /// modifiers, becomes a key trigger's key.
    ///
    /// The Inspector reads this to let a modifier chord through to the panel,
    /// which a text field never takes.
    pub fn capturing_key(&self) -> bool {
        self.draft
            .as_ref()
            .is_some_and(|draft| matches!(draft.field, ProtoField::Key(_)))
    }

    /// Handle one keystroke.
    ///
    /// Returns the change the key asks for, if the key was the panel's own.
    /// The buffer and the selection are [`TextDraft`]'s grammar; Enter and
    /// Escape keep the panel's own meaning. Escape is not claimed: it belongs
    /// to the editor's ladder, which walks down from the topmost thing, and
    /// this draft is one of the rungs the ladder knows about.
    ///
    /// A key trigger's field is a capture, not a buffer: the next key press,
    /// with the modifiers held, is the trigger's key, and Escape gives the
    /// capture up.
    pub fn handle_key(&mut self, key: &str, modifiers: gpui::Modifiers) -> Option<ProtoAction> {
        if self.capturing_key() {
            // Escape cancels the capture; the ladder also reaches it through
            // [`Self::cancel`], and both leave the same empty state.
            if key == "escape" {
                self.draft = None;
                return None;
            }
            // A modifier on its own is not a key: it only changes the spec of
            // the key pressed next, so the capture stays open.
            if crate::engine::keymap::figcraft_key(key).is_empty() {
                return None;
            }
            let mut draft = self.draft.take()?;
            draft.text = key_spec(key, modifiers);
            return self.commit_draft(draft);
        }
        let draft = self.draft.as_mut()?;
        let outcome = TextDraft::edit(&mut draft.text, &mut draft.select_all, key);
        match outcome {
            // Enter: the text means whatever the field it was typed into says.
            KeyOutcome::Commit => {
                let draft = self.draft.take()?;
                self.commit_draft(draft)
            }
            // Escape is the ladder's, and the keys the buffer did not take are
            // nobody's here: either way the draft stays open and the panel asks
            // the engine for nothing.
            KeyOutcome::Cancel | KeyOutcome::Consumed | KeyOutcome::Ignored => None,
        }
    }

    /// Commit a typed value: what it means, if it means anything.
    fn commit_draft(&mut self, draft: ProtoDraft) -> Option<ProtoAction> {
        match draft.field {
            ProtoField::FlowName(start) => {
                let name = draft.text.trim().to_owned();
                if name.is_empty() {
                    return None;
                }
                Some(ProtoAction::RenameFlow {
                    start,
                    name: Some(name),
                    description: None,
                })
            }
            ProtoField::FlowDescription(start) => Some(ProtoAction::RenameFlow {
                start,
                name: None,
                description: Some(draft.text),
            }),
            ProtoField::Background => {
                let color = Color::from_hex_or_name(draft.text.trim())?;
                Some(ProtoAction::Settings {
                    edit: SettingsEdit {
                        background: Some(color),
                        ..SettingsEdit::default()
                    },
                })
            }
            ProtoField::Url {
                index,
                action,
                new_tab,
            } => Some(ProtoAction::SetAction {
                ids: draft.ids,
                index,
                path: action_path(&draft.path, action),
                action: Action::OpenUrl {
                    url: draft.text.trim().to_owned(),
                    new_tab,
                },
            }),
            ProtoField::Duration(_) => {
                let index = draft.index?;
                let ms = draft.text.trim().parse::<f64>().ok()?;
                if !ms.is_finite() {
                    return None;
                }
                Some(ProtoAction::PatchInteraction {
                    ids: draft.ids,
                    index,
                    patch: json!({ "durationMs": ms.clamp(1.0, 10_000.0).round() }),
                })
            }
            ProtoField::Delay(_) => {
                let index = draft.index?;
                let ms = draft.text.trim().parse::<f64>().ok()?;
                if !ms.is_finite() {
                    return None;
                }
                let ms = ms.clamp(0.0, 600_000.0).round();
                let patch = match draft.trigger {
                    // A timed trigger's delay is the trigger itself.
                    Some(Trigger::AfterDelay { .. }) => {
                        json!({ "trigger": { "type": "afterDelay", "ms": ms } })
                    }
                    _ => json!({ "delayMs": ms }),
                };
                Some(ProtoAction::PatchInteraction {
                    ids: draft.ids,
                    index,
                    patch,
                })
            }
            ProtoField::Key(_) => {
                let index = draft.index?;
                let key = draft.text.trim().to_owned();
                // Editing the key keeps a release trigger a release.
                let trigger = match draft.trigger {
                    Some(Trigger::KeyRelease { .. }) => {
                        json!({ "type": "keyRelease", "key": key })
                    }
                    _ => json!({ "type": "keyPress", "key": key }),
                };
                Some(ProtoAction::PatchInteraction {
                    ids: draft.ids,
                    index,
                    patch: json!({ "trigger": trigger }),
                })
            }
            ProtoField::DeviceWidth => {
                let width = PrototypeSettings::custom_side(draft.text.trim().parse::<f64>().ok()?)?;
                Some(ProtoAction::Settings {
                    edit: SettingsEdit {
                        width: Some(width),
                        ..SettingsEdit::default()
                    },
                })
            }
            ProtoField::DeviceHeight => {
                let height =
                    PrototypeSettings::custom_side(draft.text.trim().parse::<f64>().ok()?)?;
                Some(ProtoAction::Settings {
                    edit: SettingsEdit {
                        height: Some(height),
                        ..SettingsEdit::default()
                    },
                })
            }
            ProtoField::OverlayOffset {
                index,
                action,
                dest,
                position,
                close_on_outside,
                background,
                anchor,
                offset,
                axis,
            } => {
                let value = draft.text.trim().parse::<f64>().ok()?;
                if !value.is_finite() {
                    return None;
                }
                let mut offset = offset;
                let slot = offset.get_mut(axis)?;
                *slot = value.clamp(-100_000.0, 100_000.0).round();
                Some(ProtoAction::SetAction {
                    ids: draft.ids,
                    index,
                    path: action_path(&draft.path, action),
                    action: Action::OpenOverlay {
                        dest,
                        position,
                        close_on_outside,
                        background,
                        offset: Some(offset),
                        anchor,
                    },
                })
            }
            ProtoField::EasingNumber {
                index,
                easing,
                part,
            } => {
                let value = draft.text.trim().parse::<f64>().ok()?;
                if !value.is_finite() {
                    return None;
                }
                let next = match easing {
                    Easing::CustomBezier { x1, y1, x2, y2 } => {
                        let mut values = [x1, y1, x2, y2];
                        *values.get_mut(part)? = value;
                        Easing::CustomBezier {
                            x1: values[0],
                            y1: values[1],
                            x2: values[2],
                            y2: values[3],
                        }
                    }
                    Easing::CustomSpring {
                        mass,
                        stiffness,
                        damping,
                    } => {
                        let mut values = [mass, stiffness, damping];
                        *values.get_mut(part)? = value;
                        Easing::CustomSpring {
                            mass: values[0],
                            stiffness: values[1],
                            damping: values[2],
                        }
                    }
                    _ => return None,
                };
                Some(ProtoAction::PatchInteraction {
                    ids: draft.ids,
                    index,
                    patch: json!({ "easing": serde_json::to_value(next).unwrap_or(Value::Null) }),
                })
            }
            ProtoField::SetVariableExpression { index, action } => {
                let variable = draft.variable.clone()?;
                let expression = draft.text.trim().to_owned();
                if expression.is_empty() {
                    return None;
                }
                Some(ProtoAction::SetActionJson {
                    ids: draft.ids,
                    index,
                    path: action_path(&draft.path, action),
                    action: json!({
                        "type": "setVariable",
                        "variable": variable,
                        "expression": expression,
                    }),
                })
            }
            ProtoField::SetVariableValue {
                index,
                action,
                kind,
            } => {
                let variable = draft.variable.clone()?;
                let value = parse_literal(kind, draft.text.trim())?;
                Some(ProtoAction::SetAction {
                    ids: draft.ids,
                    index,
                    path: action_path(&draft.path, action),
                    action: Action::SetVariable {
                        variable,
                        value: crate::engine::panel_variables::value_json(&value),
                        expr: None,
                    },
                })
            }
            ProtoField::Condition {
                index,
                action,
                block,
            } => {
                let expression = draft.text.trim().to_owned();
                if expression.is_empty() {
                    return None;
                }
                Some(ProtoAction::SetCondition {
                    ids: draft.ids,
                    index,
                    path: action_path(&draft.path, action),
                    block,
                    expression,
                })
            }
            ProtoField::ConditionValue {
                index,
                action,
                block,
                op,
                kind,
            } => {
                let variable = draft.variable.clone()?;
                let value = parse_literal(kind, draft.text.trim())?;
                let condition = ConditionDraft {
                    variable,
                    op,
                    value,
                }
                .expr();
                Some(ProtoAction::SetConditionExpr {
                    ids: draft.ids,
                    index,
                    path: action_path(&draft.path, action),
                    block,
                    condition,
                })
            }
            ProtoField::OverlayBackground {
                index,
                action,
                dest,
                position,
                close_on_outside,
                anchor,
                offset,
                background,
                alpha,
            } => {
                let text = draft.text.trim();
                let next = if alpha {
                    let percent = text.trim_end_matches('%').trim().parse::<f32>().ok()?;
                    if !percent.is_finite() {
                        return None;
                    }
                    background.with_alpha(percent.clamp(0.0, 100.0) / 100.0)
                } else {
                    let color = figcraft_doc::color::Color::from_hex_or_name(text)?;
                    // Six digits (or a name) keep the alpha; eight set it.
                    let digits = text.trim_start_matches('#');
                    if digits.len() == 8 && digits.chars().all(|ch| ch.is_ascii_hexdigit()) {
                        color
                    } else {
                        color.with_alpha(background.a)
                    }
                };
                Some(ProtoAction::SetAction {
                    ids: draft.ids,
                    index,
                    path: action_path(&draft.path, action),
                    action: Action::OpenOverlay {
                        dest,
                        position,
                        close_on_outside,
                        background: Some(next),
                        offset,
                        anchor,
                    },
                })
            }
            ProtoField::ScrollOffset {
                index,
                action,
                dest,
                offset,
                axis,
            } => {
                let value = draft.text.trim().parse::<f64>().ok()?;
                if !value.is_finite() {
                    return None;
                }
                let mut offset = offset;
                let slot = offset.get_mut(axis)?;
                *slot = value.clamp(-100_000.0, 100_000.0).round();
                Some(ProtoAction::SetAction {
                    ids: draft.ids,
                    index,
                    path: action_path(&draft.path, action),
                    action: Action::ScrollTo { dest, offset },
                })
            }
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface that hosts the Prototype panel must be able to do.
///
/// The panel draws and asks; the surface owns the engine and runs the changes.
/// The panel never touches the document itself, so the engine's command surface
/// stays the one operation boundary.
pub trait ProtoHost: Sized + 'static {
    /// Run a change through the engine.
    fn run_proto_action(&mut self, action: ProtoAction, cx: &mut Context<Self>);
}

/// The Prototype tab, as an element.
///
/// Everything it needs is passed in: the model to show, the panel's own state,
/// and the surface that runs the changes. It returns an element, so the
/// Inspector can put it in a tab of its own and a test can put it in a window
/// on its own.
pub fn proto_panel<T: ProtoHost>(
    model: &ProtoModel,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let mut column = div()
        .id("proto-panel")
        .debug_selector(|| "proto-panel".to_owned())
        .flex()
        .flex_col()
        .gap_3()
        .px(px(14.0))
        .py(px(12.0));

    // Nothing selected: the page's flows and the prototype's settings, and
    // nothing about a layer.
    if !model.has_selection {
        column = column.child(flows_overview(model, state, cx));
        column = column.child(separator());
        column = column.child(settings_section(model, state, cx));
        return column.into_any_element();
    }

    // A top-level frame can start a flow, so it gets the flow section first.
    if model.is_top_level_frame {
        column = column.child(flow_section(model, state, cx));
        column = column.child(separator());
    }

    if model.count.is_mixed() {
        column = column.child(mixed_interactions(model, cx));
    } else {
        column = column.child(interactions(model, state, cx));
    }

    column = column.child(separator());
    if model.scroll.in_frame || model.scroll.is_frame {
        column = column.child(scroll_section(model, state, cx));
    }
    column.into_any_element()
}

/// The page's flows, and the way to start another one.
///
/// The empty state's first half: with nothing selected, figcraft shows the
/// page's flows and a button that starts one.
fn flows_overview<T: ProtoHost>(
    model: &ProtoModel,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let mut actions = Vec::new();
    if let Some(frame) = model.free_frame {
        actions.push((
            "＋".to_owned(),
            "proto-flow-add".to_owned(),
            ProtoAction::AddFlow { start: frame },
        ));
    }
    let mut section = section_header("Flow starting points", actions, model.flows.is_empty(), cx);
    if model.flows.is_empty() {
        section = section.child(note(
            "Select a frame and add a starting point to present it as a flow.",
        ));
    }
    for flow in &model.flows {
        section = section.child(flow_row(model, flow, state, cx));
        // Its description under it.
        let description = flow.description.trim();
        if !description.is_empty() {
            section = section.child(
                div()
                    .pl(px(26.0))
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(description.to_owned()),
            );
        }
    }
    section = section.child(note(FLOW_SOURCE_NOTE));
    section
}

/// One flow's row: present it, rename it, preview it, remove it.
fn flow_row<T: ProtoHost>(
    model: &ProtoModel,
    flow: &FlowEntry,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let start = flow.start;
    let name = flow.name.clone();
    let editing = is_editing(state, ProtoField::FlowName(start));
    let shown = match state.borrow().draft.as_ref() {
        Some(draft) if draft.field == ProtoField::FlowName(start) => format!("{}|", draft.text),
        _ => name.clone(),
    };
    let draft = ProtoDraft {
        variable: None,
        field: ProtoField::FlowName(start),
        text: name,
        select_all: true,
        ids: model.ids.clone(),
        index: None,
        trigger: None,
        path: Vec::new(),
    };
    let shared = Rc::clone(state);
    let field = div()
        .id(SharedString::from(format!("proto-flow-name-{start}")))
        .debug_selector(move || format!("proto-flow-name-{start}"))
        .flex_1()
        .text_xs()
        .text_color(rgb(if editing {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_secondary
        }))
        .border_1()
        .border_color(rgb(if editing {
            theme::tokens_now().accent
        } else {
            theme::BORDER_SOFT
        }))
        .rounded_sm()
        .px(px(6.0))
        .py(px(4.0))
        .cursor_pointer()
        .child(shown)
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                state.open = None;
                state.draft = Some(draft.clone());
            }
            cx.notify();
        }));
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(action_button(
            "▶",
            format!("proto-flow-present-{start}"),
            ProtoAction::Present { start: Some(start) },
            cx,
        ))
        .child(field)
        .child(action_button(
            "▣",
            format!("proto-flow-preview-{start}"),
            ProtoAction::Preview { start: Some(start) },
            cx,
        ))
        .child(action_button(
            "−",
            format!("proto-flow-remove-{start}"),
            ProtoAction::RemoveFlow { start },
            cx,
        ))
}

/// The selected layer's own flow: it is a top-level frame, so it can start
/// one.
fn flow_section<T: ProtoHost>(
    model: &ProtoModel,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let mut actions = Vec::new();
    if model.flow.is_none() {
        // The frame the section is about is the selected one, so both
        // buttons act on it: preview it, or start its flow. The reference
        // offers them whenever the frame has no flow, not only while some
        // other frame is free to start one.
        if let Some(start) = model.ids.first().copied() {
            actions.push((
                "▣".to_owned(),
                "proto-flow-preview-frame".to_owned(),
                ProtoAction::Preview { start: Some(start) },
            ));
            actions.push((
                "＋".to_owned(),
                "proto-flow-add".to_owned(),
                ProtoAction::AddFlow { start },
            ));
        }
    }
    let mut section = section_header("Flow starting point", actions, model.flow.is_none(), cx);
    if let Some(flow) = &model.flow {
        section = section.child(flow_row(model, flow, state, cx));
        let start = flow.start;
        let description = flow.description.clone();
        let editing = is_editing(state, ProtoField::FlowDescription(start));
        let shown = match state.borrow().draft.as_ref() {
            Some(draft) if draft.field == ProtoField::FlowDescription(start) => {
                format!("{}|", draft.text)
            }
            _ => {
                if description.is_empty() {
                    "Add a description".to_owned()
                } else {
                    description.clone()
                }
            }
        };
        let draft = ProtoDraft {
            variable: None,
            field: ProtoField::FlowDescription(start),
            text: description,
            select_all: false,
            ids: model.ids.clone(),
            index: None,
            trigger: None,
            path: Vec::new(),
        };
        let shared = Rc::clone(state);
        section = section.child(
            div()
                .id(SharedString::from(format!(
                    "proto-flow-description-{start}"
                )))
                .debug_selector(move || format!("proto-flow-description-{start}"))
                .text_xs()
                .text_color(rgb(if editing {
                    theme::tokens_now().text
                } else {
                    theme::tokens_now().text_tertiary
                }))
                .cursor_pointer()
                .child(shown)
                .on_click(cx.listener(move |_host, _event, _window, cx| {
                    {
                        let mut state = shared.borrow_mut();
                        state.open = None;
                        state.draft = Some(draft.clone());
                    }
                    cx.notify();
                })),
        );
    }
    section = section.child(note(FLOW_SOURCE_NOTE));
    section
}

/// The selected layers' interactions.
fn interactions<T: ProtoHost>(
    model: &ProtoModel,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let mut right = div().flex().items_center().gap_2();
    if !model.targets.is_empty() {
        right = right.child(add_interaction_button(model, state, cx));
    }
    let mut section = section_header_with(
        "Interactions",
        right,
        matches!(model.count, Fold::One(0)) || model.count.is_unset(),
    );
    for row in &model.interactions {
        section = section.child(interaction_row(model, row, state, cx));
    }
    let editing = state.borrow().editing;
    if let Some((node, index)) = editing {
        // The editor is about one layer: it closes when the selection moves
        // to another one.
        if model.ids.first().copied() == Some(node) {
            if let Some(row) = model.interactions.iter().find(|row| row.index == index) {
                section = section.child(interaction_editor(model, row, state, cx));
            }
        }
    }
    section = section.child(note(SAVE_PATH_NOTE));
    section
}

/// The button that adds an interaction and opens its editor.
///
/// The reference opens the editor of the interaction it just made. An add
/// appends to the list, so the new one's index is the number of rows there
/// are now, which the panel knows before the command runs.
fn add_interaction_button<T: ProtoHost>(
    model: &ProtoModel,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let index = model.interactions.len();
    let node = model.ids.first().copied();
    let action = ProtoAction::AddInteraction {
        ids: model.targets.clone(),
        trigger: Trigger::OnClick,
        action: model.default_action(),
    };
    let shared = Rc::clone(state);
    action_button_look("＋", "proto-interaction-add").on_click(cx.listener(
        move |host, _event, _window, cx| {
            if let Some(node) = node {
                shared.borrow_mut().editing = Some((node, index));
            }
            host.run_proto_action(action.clone(), cx);
        },
    ))
}

/// The selected layers hold different interactions.
///
/// figcraft's answer to a selection that disagrees: one button replaces them
/// all with a single click interaction, and another clears them. The list is
/// not shown, because there is no one list to show.
fn mixed_interactions<T: ProtoHost>(model: &ProtoModel, cx: &mut Context<T>) -> impl IntoElement {
    let mut actions = Vec::new();
    if !model.ids.is_empty() {
        actions.push((
            "＋".to_owned(),
            "proto-interaction-replace".to_owned(),
            ProtoAction::ReplaceInteractions {
                ids: model.ids.clone(),
                trigger: Trigger::OnClick,
                action: model.default_action(),
            },
        ));
    }
    let mut section = section_header("Interactions", actions, false, cx);
    section = section.child(note("Mixed interactions: click + to replace them"));
    section = section.child(action_button(
        "Remove all",
        "proto-interaction-clear".to_owned(),
        ProtoAction::ClearInteractions {
            ids: model.ids.clone(),
        },
        cx,
    ));
    section
}

/// One interaction's row: the trigger, what it does, and the way to remove it.
fn interaction_row<T: ProtoHost>(
    model: &ProtoModel,
    row: &InteractionRow,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let index = row.index;
    // The layer the row is about, when there is one: a row without a layer
    // cannot be opened, so it is never the open one.
    let node = model.ids.first().copied();
    let open = node.is_some_and(|node| state.borrow().editing == Some((node, index)));
    let trigger = match &row.trigger {
        Fold::One(text) => text.clone(),
        Fold::Unset => NOT_SET.to_owned(),
        Fold::Mixed => MIXED.to_owned(),
    };
    let summary = match &row.summary {
        Fold::One(text) => text.clone(),
        Fold::Unset => NOT_SET.to_owned(),
        Fold::Mixed => MIXED.to_owned(),
    };
    let shared = Rc::clone(state);
    let body = div()
        .id(SharedString::from(format!("proto-interaction-{index}")))
        .debug_selector(move || format!("proto-interaction-{index}"))
        .flex_1()
        .flex()
        .flex_col()
        .gap_1()
        .cursor_pointer()
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                let here = node.map(|node| (node, index));
                state.editing = if here.is_some() && state.editing == here {
                    None
                } else {
                    here
                };
                state.open = None;
                state.draft = None;
            }
            cx.notify();
        }))
        // A small connection glyph, as figcraft draws one.
        .child(
            div()
                .size(px(10.0))
                .rounded_full()
                .border_1()
                .border_color(rgb(theme::tokens_now().accent))
                .bg(rgb(theme::tokens_now().selected_row)),
        )
        .child(
            div()
                .text_xs()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child(trigger),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(summary),
        );
    div()
        .flex()
        .items_start()
        .gap_2()
        .px(px(6.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(if open {
            theme::tokens_now().selected_row
        } else {
            theme::tokens_now().bg
        }))
        .child(body)
        .child(action_button(
            "−",
            format!("proto-interaction-remove-{index}"),
            ProtoAction::RemoveInteraction {
                ids: model.targets.clone(),
                index,
            },
            cx,
        ))
}

/// The editor for one interaction: its trigger, what it does, and how it
/// gets there.
///
/// Inline rather than floating: Spool's Inspector has no surface that owns a
/// popover, so the editor opens under the row it belongs to.
fn interaction_editor<T: ProtoHost>(
    model: &ProtoModel,
    row: &InteractionRow,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let index = row.index;
    let Some(interaction) = row.interaction.clone() else {
        return div().into_any_element();
    };
    state.borrow_mut().editing_ids = model.targets.clone();
    let mut block = div()
        .id(SharedString::from(format!(
            "proto-interaction-editor-{index}"
        )))
        .debug_selector(move || format!("proto-interaction-editor-{index}"))
        .flex()
        .flex_col()
        .gap_2()
        .px(px(8.0))
        .py(px(8.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().field));

    // ── The trigger ──
    block = block.child(sublabel("Trigger"));
    let trigger_label = trigger_kind(&interaction.trigger).to_owned();
    let open = state.borrow().open == Some(ProtoMenu::Trigger(index));
    let shared = Rc::clone(state);
    let control = dropdown(
        &trigger_label,
        format!("proto-interaction-trigger-{index}"),
        open,
    )
    .on_click(cx.listener(move |_host, _event, _window, cx| {
        {
            let mut state = shared.borrow_mut();
            state.open = if state.open == Some(ProtoMenu::Trigger(index)) {
                None
            } else {
                Some(ProtoMenu::Trigger(index))
            };
            state.draft = None;
        }
        cx.notify();
    }));
    block = block.child(control);
    if open {
        let ids = model.targets.clone();
        let mut list = menu_box();
        for kind in TRIGGERS {
            let next = trigger_of(kind, &interaction.trigger);
            list = list.child(menu_item(
                kind,
                &format!("proto-interaction-trigger-option-{index}-{kind}"),
                ProtoAction::PatchInteraction {
                    ids: ids.clone(),
                    index,
                    patch: json!({ "trigger": serde_json::to_value(&next).unwrap_or(Value::Null) }),
                },
                cx,
            ));
        }
        block = block.child(list);
    }

    // A mouse trigger's delay, a timed one's, and a key trigger's key.
    match &interaction.trigger {
        Trigger::MouseEnter | Trigger::MouseLeave | Trigger::MouseDown | Trigger::MouseUp => {
            block = block.child(field_row(
                "Delay",
                &format!("{} ms", interaction.delay_ms),
                format!("proto-interaction-delay-{index}"),
                ProtoField::Delay(index),
                interaction.delay_ms.to_string(),
                model.targets.clone(),
                index,
                Some(interaction.trigger.clone()),
                Vec::new(),
                state,
                cx,
            ));
        }
        Trigger::AfterDelay { ms } => {
            block = block.child(field_row(
                "Delay",
                &format!("{ms} ms"),
                format!("proto-interaction-delay-{index}"),
                ProtoField::Delay(index),
                ms.to_string(),
                model.targets.clone(),
                index,
                Some(interaction.trigger.clone()),
                Vec::new(),
                state,
                cx,
            ));
        }
        Trigger::KeyPress { key } | Trigger::KeyRelease { key } => {
            let editing = is_editing(state, ProtoField::Key(index));
            let draft = ProtoDraft {
                variable: None,
                field: ProtoField::Key(index),
                text: key.clone(),
                select_all: true,
                ids: model.targets.clone(),
                index: Some(index),
                trigger: Some(interaction.trigger.clone()),
                path: Vec::new(),
            };
            let shown = match state.borrow().draft.as_ref() {
                Some(current) if current.field == ProtoField::Key(index) => {
                    "Press a key…".to_owned()
                }
                _ => {
                    if key.is_empty() {
                        "Click to record a key".to_owned()
                    } else {
                        key.clone()
                    }
                }
            };
            let key_field = typed_field(
                shown,
                format!("proto-interaction-key-{index}"),
                editing,
                Vec::new(),
                draft,
                state,
                cx,
            );
            // The controller menu beside the key: a button names itself.
            let open = state.borrow().open == Some(ProtoMenu::Gamepad(index));
            let shared = Rc::clone(state);
            let controller = dropdown(
                "Controller",
                format!("proto-interaction-controller-{index}"),
                open,
            )
            .on_click(cx.listener(move |_host, _event, _window, cx| {
                {
                    let mut state = shared.borrow_mut();
                    state.open = if state.open == Some(ProtoMenu::Gamepad(index)) {
                        None
                    } else {
                        Some(ProtoMenu::Gamepad(index))
                    };
                    state.draft = None;
                }
                cx.notify();
            }));
            // When it fires (as the key goes down or comes up): one button that flips it.
            let release = matches!(interaction.trigger, Trigger::KeyRelease { .. });
            let phase = action_button(
                if release { "On release" } else { "On press" },
                format!("proto-interaction-key-phase-{index}"),
                ProtoAction::PatchInteraction {
                    ids: model.targets.clone(),
                    index,
                    patch: json!({
                        "trigger": {
                            "type": if release { "keyPress" } else { "keyRelease" },
                            "key": key.clone(),
                        }
                    }),
                },
                cx,
            );
            block = block.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(key_field)
                    .child(phase)
                    .child(controller),
            );
            // How long it is held first: the interaction's delay.
            block = block.child(field_row(
                "Hold",
                &format!("{} ms", interaction.delay_ms),
                format!("proto-interaction-key-hold-{index}"),
                ProtoField::Delay(index),
                interaction.delay_ms.to_string(),
                model.targets.clone(),
                index,
                Some(interaction.trigger.clone()),
                Vec::new(),
                state,
                cx,
            ));
            if open {
                let ids = model.targets.clone();
                let mut list = menu_box();
                for (button, (_, playstation, switch)) in
                    GAMEPAD_BUTTONS.into_iter().zip(GAMEPAD_BUTTON_NAMES)
                {
                    // The same button as the other controllers call it (not a
                    // shortcut: `+` is a name).
                    let label = format!("{button}  {playstation} · {switch}");
                    // A release trigger stays a release when its button changes.
                    let next = if matches!(interaction.trigger, Trigger::KeyRelease { .. }) {
                        Trigger::KeyRelease {
                            key: button.to_owned(),
                        }
                    } else {
                        Trigger::KeyPress {
                            key: button.to_owned(),
                        }
                    };
                    list = list.child(menu_item(
                        &label,
                        &format!("proto-interaction-controller-option-{index}-{button}"),
                        ProtoAction::PatchInteraction {
                            ids: ids.clone(),
                            index,
                            patch: json!({
                                "trigger": serde_json::to_value(&next).unwrap_or(Value::Null)
                            }),
                        },
                        cx,
                    ));
                }
                block = block.child(list);
            }
        }
        _ => {}
    }

    // ── The actions ──
    block = block.child(separator());
    block = block.child(sublabel(if interaction.actions.len() > 1 {
        "Actions"
    } else {
        "Action"
    }));
    for (action_index, action) in interaction.actions.iter().enumerate() {
        block = block.child(action_editor(
            model,
            index,
            &[],
            action_index,
            interaction.actions.len(),
            action,
            state,
            cx,
        ));
    }
    // A new action, of a kind picked first: at the end of the list, or in a block.
    block = block.child(add_action_button(
        format!("proto-interaction-{index}-add-action"),
        index,
        vec![interaction.actions.len()],
        state,
        cx,
    ));
    let add_open = {
        let state = state.borrow();
        match &state.open {
            Some(ProtoMenu::AddAction { index: at }) if *at == index => {
                Some(state.add_path.clone())
            }
            _ => None,
        }
    };
    if let Some(path) = add_open {
        let ids = model.targets.clone();
        let mut list = menu_box();
        for kind in ACTION_KINDS {
            let Some(next) = model.action_of(kind, &None) else {
                continue;
            };
            list = list.child(menu_item(
                kind,
                &format!("proto-add-action-option-{index}-{kind}"),
                ProtoAction::AddAction {
                    ids: ids.clone(),
                    index,
                    path: path.clone(),
                    action: next,
                },
                cx,
            ));
        }
        block = block.child(list);
    }

    // ── The animation ──
    if interaction.actions.iter().any(animates) {
        block = block.child(separator());
        block = block.child(sublabel("Animation"));
        let open = state.borrow().open == Some(ProtoMenu::Transition(index));
        let shared = Rc::clone(state);
        let control = dropdown(
            interaction.transition.label(),
            format!("proto-interaction-transition-{index}"),
            open,
        )
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                state.open = if state.open == Some(ProtoMenu::Transition(index)) {
                    None
                } else {
                    Some(ProtoMenu::Transition(index))
                };
                state.draft = None;
            }
            cx.notify();
        }));
        block = block.child(control);
        if open {
            let ids = model.targets.clone();
            let mut list = menu_box();
            for kind in TRANSITIONS {
                let next = transition_of(kind, interaction.transition);
                list = list.child(menu_item(
                    kind,
                    &format!("proto-interaction-transition-option-{index}-{kind}"),
                    ProtoAction::PatchInteraction {
                        ids: ids.clone(),
                        index,
                        patch: json!({ "transition": serde_json::to_value(next).unwrap_or(Value::Null) }),
                    },
                    cx,
                ));
            }
            block = block.child(list);
        }
        if let Some(direction) = interaction.transition.direction() {
            let mut row = div().flex().items_center().gap_2();
            for (label, next) in [
                ("Left", Direction::Left),
                ("Right", Direction::Right),
                ("Up", Direction::Top),
                ("Down", Direction::Bottom),
            ] {
                let active = direction == next;
                let ids = model.targets.clone();
                let transition = interaction.transition.with_direction(next);
                row = row.child(
                    div()
                        .id(SharedString::from(format!(
                            "proto-interaction-direction-{index}-{label}"
                        )))
                        .debug_selector(move || {
                            format!("proto-interaction-direction-{index}-{label}")
                        })
                        .flex_1()
                        .text_xs()
                        .text_color(rgb(if active {
                            theme::tokens_now().accent
                        } else {
                            theme::tokens_now().text_secondary
                        }))
                        .border_1()
                        .border_color(rgb(if active {
                            theme::tokens_now().accent
                        } else {
                            theme::BORDER_SOFT
                        }))
                        .rounded_sm()
                        .px(px(4.0))
                        .py(px(3.0))
                        .text_center()
                        .cursor_pointer()
                        .child(label)
                        .on_click(cx.listener(move |host, _event, _window, cx| {
                            host.run_proto_action(
                                ProtoAction::PatchInteraction {
                                    ids: ids.clone(),
                                    index,
                                    patch: json!({
                                        "transition":
                                            serde_json::to_value(transition).unwrap_or(Value::Null)
                                    }),
                                },
                                cx,
                            );
                        })),
                );
            }
            block = block.child(row);
        }
        // The easing and the duration. An instant transition shows nothing in
        // between, so the reference hides the whole timing block for it.
        if !matches!(interaction.transition, Transition::Instant) {
            let open = state.borrow().open == Some(ProtoMenu::Easing(index));
            let shared = Rc::clone(state);
            let control = dropdown(
                interaction.easing.label(),
                format!("proto-interaction-easing-{index}"),
                open,
            )
            .on_click(cx.listener(move |_host, _event, _window, cx| {
                {
                    let mut state = shared.borrow_mut();
                    let opening = state.open != Some(ProtoMenu::Easing(index));
                    state.open = if opening {
                        Some(ProtoMenu::Easing(index))
                    } else {
                        None
                    };
                    if opening {
                        // The curve plays when the easing control opens, so the
                        // easing is shown as a curve and not only as its name.
                        state.curve = Some((index, std::time::Instant::now()));
                    }
                    state.draft = None;
                }
                cx.notify();
            }));
            block = block.child(control);
            if open {
                let ids = model.targets.clone();
                let mut list = menu_box();
                for easing in Easing::ALL {
                    list = list.child(easing_item(
                        easing.label(),
                        &format!("proto-interaction-easing-option-{index}-{}", easing.label()),
                        index,
                        easing,
                        ids.clone(),
                        state,
                        cx,
                    ));
                }
                // A custom easing starts at the reference's own default and is then
                // edited by its numbers below.
                for (label, next) in [
                    ("Custom bezier", Easing::CUSTOM_BEZIER),
                    ("Custom spring", Easing::CUSTOM_SPRING),
                ] {
                    list = list.child(easing_item(
                        label,
                        &format!("proto-interaction-easing-option-{index}-{label}"),
                        index,
                        next,
                        ids.clone(),
                        state,
                        cx,
                    ));
                }
                block = block.child(list);
            }
            // A custom easing is edited by its own numbers.
            let custom: Vec<(&str, f64)> = match interaction.easing {
                Easing::CustomBezier { x1, y1, x2, y2 } => {
                    vec![("x1", x1), ("y1", y1), ("x2", x2), ("y2", y2)]
                }
                Easing::CustomSpring {
                    mass,
                    stiffness,
                    damping,
                } => vec![
                    ("mass", mass),
                    ("stiffness", stiffness),
                    ("damping", damping),
                ],
                _ => Vec::new(),
            };
            if !custom.is_empty() {
                block = block.child(sublabel("Custom easing"));
                for (part, (label, value)) in custom.into_iter().enumerate() {
                    block = block.child(field_row(
                        label,
                        &value.to_string(),
                        format!("proto-interaction-easing-{label}-{index}"),
                        ProtoField::EasingNumber {
                            index,
                            easing: interaction.easing,
                            part,
                        },
                        value.to_string(),
                        model.targets.clone(),
                        index,
                        None,
                        Vec::new(),
                        state,
                        cx,
                    ));
                }
            }
            if interaction.easing.is_spring() {
                // A spring plays until it settles: its duration follows from its
                // settings, so it is shown rather than edited.
                let selector = format!("proto-interaction-spring-duration-{index}");
                block = block.child(labeled_row(
                    "Duration",
                    div()
                        .id(SharedString::from(selector.clone()))
                        .debug_selector(move || selector.clone())
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .child(duration_text(interaction.easing, interaction.duration_ms)),
                ));
                block = block.child(note(
                    "A spring plays until it settles: its mass, stiffness and damping set how long",
                ));
            } else {
                block = block.child(field_row(
                    "Duration",
                    &format!("{} ms", interaction.duration_ms),
                    format!("proto-interaction-duration-{index}"),
                    ProtoField::Duration(index),
                    interaction.duration_ms.to_string(),
                    model.targets.clone(),
                    index,
                    None,
                    Vec::new(),
                    state,
                    cx,
                ));
            }
            block = block.child(easing_curve(
                index,
                interaction.easing,
                interaction.duration_ms,
                state,
                cx,
            ));
        }
    }

    block.into_any_element()
}

/// One action of an interaction: its kind (a menu that replaces it) and its
/// own fields.
///
/// `action_index` is the action's place in the list `prefix` names, and it is
/// what every edit here addresses: `proto.action.set` takes the interaction's
/// index and the action's whole path, so an edit of the second action cannot
/// land on the first.
#[expect(
    clippy::too_many_arguments,
    reason = "the editor reads independent parts of the prototype model"
)]
fn action_editor<T: ProtoHost>(
    model: &ProtoModel,
    index: usize,
    prefix: &[usize],
    action_index: usize,
    count: usize,
    action: &Action,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let path: Vec<usize> = prefix.iter().copied().chain([action_index]).collect();
    let at = path_slug(&path);
    let mut block = div().flex().flex_col().gap_2();
    let menu = ProtoMenu::ActionKind(ActionAt {
        index,
        path: path.clone(),
    });
    let open = state.borrow().open.as_ref() == Some(&menu);
    let shared = Rc::clone(state);
    let control = dropdown(
        action.label(),
        format!("proto-interaction-action-{index}-{at}"),
        open,
    )
    .on_click(cx.listener(move |_host, _event, _window, cx| {
        {
            let mut state = shared.borrow_mut();
            state.open = if state.open.as_ref() == Some(&menu) {
                None
            } else {
                Some(menu.clone())
            };
            state.draft = None;
        }
        cx.notify();
    }));
    // The row's own edits: move it in the list, or take it out.
    let ids = model.targets.clone();
    let mut edits = div().flex().items_center().gap_1().child(control);
    if action_index > 0 {
        edits = edits.child(action_button(
            "↑",
            format!("proto-action-{index}-{action_index}-up"),
            ProtoAction::MoveAction {
                ids: ids.clone(),
                index,
                path: path.clone(),
                to: action_index - 1,
            },
            cx,
        ));
    }
    if action_index + 1 < count {
        edits = edits.child(action_button(
            "↓",
            format!("proto-action-{index}-{action_index}-down"),
            ProtoAction::MoveAction {
                ids: ids.clone(),
                index,
                path: path.clone(),
                to: action_index + 1,
            },
            cx,
        ));
    }
    edits = edits.child(action_button(
        "×",
        format!("proto-action-{index}-{action_index}-remove"),
        ProtoAction::RemoveAction {
            ids,
            index,
            path: path.clone(),
        },
        cx,
    ));
    block = block.child(edits);
    if open {
        let ids = model.targets.clone();
        let current = Some(action.clone());
        let mut list = menu_box();
        for kind in ACTION_KINDS {
            let Some(next) = model.action_of(kind, &current) else {
                continue;
            };
            list = list.child(menu_item(
                kind,
                &format!("proto-interaction-action-option-{index}-{at}-{kind}"),
                ProtoAction::SetAction {
                    ids: ids.clone(),
                    index,
                    path: path.clone(),
                    action: next,
                },
                cx,
            ));
        }
        block = block.child(list);
    }
    block = block.child(action_fields(
        model,
        index,
        prefix,
        action_index,
        action,
        state,
        cx,
    ));
    block
}

/// The height of the easing curve preview, in points.
const CURVE_H: f32 = 72.0;
/// The curve's inset inside its box.
const CURVE_PAD: GPoint<f32> = point(10.0, 12.0);
/// How many segments the curve is drawn with.
const CURVE_STEPS: u32 = 48;
/// The dot rests at the end this long each time round (seconds).
const CURVE_HOLD: f64 = 0.6;

/// How long an interaction's animation lasts, as the panel words it: a
/// spring's own settling time, or the duration that was set.
fn duration_text(easing: Easing, duration_ms: u32) -> String {
    format!("{:.0} ms", easing.seconds(duration_ms) * 1000.0)
}

/// The easing curve, with a dot running along it while the pointer is over it
/// (it rests at the end otherwise, so an idle panel draws no frames).
fn easing_curve<T: ProtoHost>(
    index: usize,
    easing: Easing,
    duration_ms: u32,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let hover_state = Rc::clone(state);
    let paint_state = Rc::clone(state);
    let selector = format!("proto-interaction-curve-{index}");
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .w_full()
        .h(px(CURVE_H))
        .on_hover(cx.listener(move |_host, hovered: &bool, _window, cx| {
            let mut state = hover_state.borrow_mut();
            state.curve = hovered.then(|| (index, std::time::Instant::now()));
            cx.notify();
        }))
        .child(
            canvas(
                |bounds, _window, _app| bounds,
                move |bounds, _prepainted, window, _app| {
                    let elapsed = paint_state
                        .borrow()
                        .curve
                        .filter(|(i, _)| *i == index)
                        .map(|(_, at)| at.elapsed().as_secs_f64());
                    let period = easing.seconds(duration_ms).max(0.05) + CURVE_HOLD;
                    let phase = match elapsed {
                        Some(elapsed) => {
                            window.request_animation_frame();
                            ((elapsed % period) / (period - CURVE_HOLD)).min(1.0)
                        }
                        None => 1.0,
                    };
                    paint_easing_curve(bounds, easing, phase, window);
                },
            )
            .absolute()
            .size_full(),
        )
        .into_any_element()
}

/// Draw `easing`'s curve in `bounds` (x = time, y = progress, up), a dot at `phase`.
fn paint_easing_curve(bounds: Bounds<Pixels>, easing: Easing, phase: f64, window: &mut Window) {
    let accent = Hsla::from(rgb(theme::tokens_now().accent));
    window.paint_quad(PaintQuad {
        bounds,
        corner_radii: Corners::all(px(5.0)),
        background: Hsla::from(rgb(theme::tokens_now().bg)).into(),
        border_widths: Edges::all(px(0.0)),
        border_color: Hsla::transparent_black(),
        border_style: Default::default(),
    });
    let inner = Bounds::new(
        point(
            bounds.origin.x + px(CURVE_PAD.x),
            bounds.origin.y + px(CURVE_PAD.y),
        ),
        size(
            bounds.size.width - px(2.0 * CURVE_PAD.x),
            bounds.size.height - px(2.0 * CURVE_PAD.y),
        ),
    );
    let at = |x: f64| {
        let y = easing.eval(x) as f32;
        point(
            px(f32::from(inner.origin.x) + f32::from(inner.size.width) * x as f32),
            px(f32::from(inner.origin.y) + f32::from(inner.size.height) * (1.0 - y)),
        )
    };
    let mut path = PathBuilder::stroke(px(1.5));
    path.move_to(at(0.0));
    for i in 1..=CURVE_STEPS {
        path.line_to(at(f64::from(i) / f64::from(CURVE_STEPS)));
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, accent);
    }
    let dot = at(phase.clamp(0.0, 1.0));
    window.paint_quad(PaintQuad {
        bounds: Bounds::new(
            point(dot.x - px(3.0), dot.y - px(3.0)),
            size(px(6.0), px(6.0)),
        ),
        corner_radii: Corners::all(px(3.0)),
        background: accent.into(),
        border_widths: Edges::all(px(0.0)),
        border_color: Hsla::transparent_black(),
        border_style: Default::default(),
    });
}

/// The action kinds the picker offers, in figcraft's order.
pub const ACTION_KINDS: [&str; 8] = [
    "Navigate to",
    "Back",
    "Scroll to",
    "Open overlay",
    "Swap overlay",
    "Close overlay",
    "Open link",
    "Change to",
];

/// Whether an action plays an animation, so the interaction's transition
/// applies to it.
fn animates(action: &Action) -> bool {
    !matches!(
        action,
        Action::OpenUrl { .. }
            | Action::SetVariable { .. }
            | Action::SetVariableMode { .. }
            | Action::CloseOverlay
            | Action::Conditional { .. }
    )
}

/// The action's own fields: where it goes, and what else it does.
///
/// `action_index` is the action's place in the list `prefix` names: every edit
/// here replaces that action and no other.
fn action_fields<T: ProtoHost>(
    model: &ProtoModel,
    index: usize,
    prefix: &[usize],
    action_index: usize,
    action: &Action,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let path: Vec<usize> = prefix.iter().copied().chain([action_index]).collect();
    let at = path_slug(&path);
    let mut block = div().flex().flex_col().gap_2();
    match action {
        Action::Navigate {
            dest,
            preserve_scroll,
        } => {
            block = block.child(destination_field(
                model, index, &path, action, *dest, state, cx,
            ));
            block = block.child(checkbox_row(
                "Preserve scroll position",
                *preserve_scroll,
                &format!("proto-interaction-preserve-scroll-{index}-{action_index}"),
                ProtoAction::SetAction {
                    ids: model.targets.clone(),
                    index,
                    path: path.clone(),
                    action: Action::Navigate {
                        dest: *dest,
                        preserve_scroll: !preserve_scroll,
                    },
                },
                cx,
            ));
        }
        Action::OpenOverlay {
            position,
            close_on_outside,
            background,
            offset,
            anchor,
            ..
        } => {
            let Some(dest) = action.dest() else {
                return block.into_any_element();
            };
            block = block.child(destination_field(
                model, index, &path, action, dest, state, cx,
            ));
            block = block.child(sublabel("Overlay position"));
            let menu = ProtoMenu::OverlayPosition(ActionAt {
                index,
                path: path.clone(),
            });
            let open = state.borrow().open.as_ref() == Some(&menu);
            let shared = Rc::clone(state);
            let control = dropdown(
                position.label(),
                format!("proto-interaction-overlay-position-{index}-{at}"),
                open,
            )
            .on_click(cx.listener(move |_host, _event, _window, cx| {
                {
                    let mut state = shared.borrow_mut();
                    state.open = if state.open.as_ref() == Some(&menu) {
                        None
                    } else {
                        Some(menu.clone())
                    };
                    state.draft = None;
                }
                cx.notify();
            }));
            block = block.child(control);
            if open {
                let ids = model.targets.clone();
                let mut list = menu_box();
                for candidate in OverlayPosition::ALL {
                    let next = with_overlay_position(action, candidate);
                    list = list.child(menu_item(
                        candidate.label(),
                        &format!(
                            "proto-interaction-overlay-position-option-{index}-{at}-{}",
                            candidate.label()
                        ),
                        ProtoAction::SetAction {
                            ids: ids.clone(),
                            index,
                            path: path.clone(),
                            action: next,
                        },
                        cx,
                    ));
                }
                block = block.child(list);
            }
            // Where it hangs off: the screen, or the layer that opened it.
            block = block.child(sublabel("Anchor"));
            let menu = ProtoMenu::OverlayAnchor(ActionAt {
                index,
                path: path.clone(),
            });
            let open = state.borrow().open == Some(menu.clone());
            let shared = Rc::clone(state);
            let anchor_label = OVERLAY_ANCHORS
                .iter()
                .find(|(candidate, _)| candidate == anchor)
                .map(|(_, label)| *label)
                .unwrap_or("Whole screen");
            let control = dropdown(
                anchor_label,
                format!("proto-interaction-overlay-anchor-{index}-{at}"),
                open,
            )
            .on_click(cx.listener(move |_host, _event, _window, cx| {
                {
                    let mut state = shared.borrow_mut();
                    state.open = if state.open == Some(menu.clone()) {
                        None
                    } else {
                        Some(menu.clone())
                    };
                    state.draft = None;
                }
                cx.notify();
            }));
            block = block.child(control);
            if open {
                let ids = model.targets.clone();
                let mut list = menu_box();
                for (candidate, label) in OVERLAY_ANCHORS {
                    let next = with_overlay_anchor(action, candidate);
                    list = list.child(menu_item(
                        label,
                        &format!("proto-interaction-overlay-anchor-option-{index}-{at}-{label}"),
                        ProtoAction::SetAction {
                            ids: ids.clone(),
                            index,
                            path: path.clone(),
                            action: next,
                        },
                        cx,
                    ));
                }
                block = block.child(list);
            }
            // A manual place, from the top-left of what it hangs off.
            block = block.child(sublabel("Offset"));
            let offset_now = offset.unwrap_or([0.0, 0.0]);
            let mut row = div().flex().items_center().gap_2();
            for (axis, label) in ["X", "Y"].into_iter().enumerate() {
                let value = offset_now[axis].to_string();
                row = row.child(div().flex_1().child(field_row(
                    label,
                    &value,
                    format!(
                        "proto-interaction-overlay-offset-{}-{index}-{action_index}",
                        label.to_ascii_lowercase()
                    ),
                    ProtoField::OverlayOffset {
                        index,
                        action: action_index,
                        dest,
                        position: *position,
                        close_on_outside: *close_on_outside,
                        background: *background,
                        anchor: *anchor,
                        offset: offset_now,
                        axis,
                    },
                    value.clone(),
                    model.targets.clone(),
                    index,
                    None,
                    path.clone(),
                    state,
                    cx,
                )));
            }
            block = block.child(row);
            // A wash behind the overlay, off until asked for.
            block = block.child(checkbox_row(
                "Add background behind overlay",
                background.is_some(),
                &format!("proto-interaction-overlay-background-{index}-{action_index}"),
                ProtoAction::SetAction {
                    ids: model.targets.clone(),
                    index,
                    path: path.clone(),
                    action: Action::OpenOverlay {
                        dest,
                        position: *position,
                        close_on_outside: *close_on_outside,
                        background: match background {
                            Some(_) => None,
                            None => Some(figcraft_doc::color::Color::new(0.0, 0.0, 0.0, 0.25)),
                        },
                        offset: *offset,
                        anchor: *anchor,
                    },
                },
                cx,
            ));
            if let Some(bg) = background {
                let mut row = div().flex().items_center().gap_2();
                for (alpha, label, text) in [
                    (false, "Hex", bg.to_hex()),
                    (true, "%", format!("{}", (bg.a * 100.0).round())),
                ] {
                    row = row.child(div().flex_1().child(field_row(
                        label,
                        &text,
                        format!(
                            "proto-interaction-overlay-background-{}-{index}-{action_index}",
                            if alpha { "alpha" } else { "hex" }
                        ),
                        ProtoField::OverlayBackground {
                            index,
                            action: action_index,
                            dest,
                            position: *position,
                            close_on_outside: *close_on_outside,
                            anchor: *anchor,
                            offset: *offset,
                            background: *bg,
                            alpha,
                        },
                        text.clone(),
                        model.targets.clone(),
                        index,
                        None,
                        path.clone(),
                        state,
                        cx,
                    )));
                }
                block = block.child(row);
            }
            block = block.child(checkbox_row(
                "Close when clicking outside",
                *close_on_outside,
                &format!("proto-interaction-close-on-outside-{index}-{action_index}"),
                ProtoAction::SetAction {
                    ids: model.targets.clone(),
                    index,
                    path: path.clone(),
                    action: with_close_on_outside(action),
                },
                cx,
            ));
        }
        Action::SwapOverlay { dest } | Action::ChangeTo { dest } => {
            block = block.child(destination_field(
                model, index, &path, action, *dest, state, cx,
            ));
        }
        Action::ScrollTo { dest, offset } => {
            let (dest, offset) = (*dest, *offset);
            block = block.child(destination_field(
                model, index, &path, action, dest, state, cx,
            ));
            // Where the layer ends up from the top-left of what scrolls (room
            // for a fixed header).
            block = block.child(sublabel("Offset"));
            let mut row = div().flex().items_center().gap_2();
            for (axis, label) in ["X", "Y"].into_iter().enumerate() {
                let value = offset[axis].to_string();
                row = row.child(div().flex_1().child(field_row(
                    label,
                    &value,
                    format!(
                        "proto-interaction-scroll-{}-{index}-{action_index}",
                        label.to_ascii_lowercase()
                    ),
                    ProtoField::ScrollOffset {
                        index,
                        action: action_index,
                        dest,
                        offset,
                        axis,
                    },
                    value.clone(),
                    model.targets.clone(),
                    index,
                    None,
                    path.clone(),
                    state,
                    cx,
                )));
            }
            block = block.child(row);
        }
        Action::OpenUrl { url, new_tab } => {
            block = block.child(field_row(
                "Link",
                url,
                format!("proto-interaction-url-{index}-{action_index}"),
                ProtoField::Url {
                    index,
                    action: action_index,
                    new_tab: *new_tab,
                },
                url.clone(),
                model.targets.clone(),
                index,
                None,
                path.clone(),
                state,
                cx,
            ));
            block = block.child(checkbox_row(
                "Open in new tab",
                *new_tab,
                &format!("proto-interaction-new-tab-{index}-{action_index}"),
                ProtoAction::SetAction {
                    ids: model.targets.clone(),
                    index,
                    path: path.clone(),
                    action: Action::OpenUrl {
                        url: url.clone(),
                        new_tab: !new_tab,
                    },
                },
                cx,
            ));
        }
        // Back and Close overlay have no settings, and the set-variable,
        // conditional and video actions have their own editors in figcraft,
        // which this slice does not port (Spool has no video layers yet).
        Action::Conditional { blocks } => {
            // Each block: if / else if / else, how many actions it runs, and the
            // way to remove it.
            for (branch_index, branch) in blocks.iter().enumerate() {
                let branch_path: Vec<usize> = path.iter().copied().chain([branch_index]).collect();
                let title = match &branch.condition {
                    Some(condition) => format!("If {}", condition.display(&model.variables)),
                    None => "Else".to_owned(),
                };
                let mut row = div().flex().items_center().gap_2();
                row = row.child(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .child(title),
                );
                row = row.child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .child(format!("{} actions", branch.actions.len())),
                );
                row = row.child(action_button(
                    "×",
                    format!("proto-conditional-{index}-{action_index}-remove-{branch_index}"),
                    ProtoAction::RemoveBlock {
                        ids: model.targets.clone(),
                        index,
                        path: path.clone(),
                        block: branch_index,
                    },
                    cx,
                ));
                block = block.child(row);
                // Its actions: each is a real editor at its own path, and
                // another can be added.
                for (position, inner) in branch.actions.iter().enumerate() {
                    block = block.child(action_editor(
                        model,
                        index,
                        &branch_path,
                        position,
                        branch.actions.len(),
                        inner,
                        state,
                        cx,
                    ));
                }
                block = block.child(add_action_button(
                    format!("proto-conditional-{index}-{action_index}-{branch_index}-add-action"),
                    index,
                    branch_path
                        .iter()
                        .copied()
                        .chain([branch.actions.len()])
                        .collect(),
                    state,
                    cx,
                ));
                // Its condition: the builder when the condition is one it can
                // compose, and the text field that writes anything else.
                if let Some(condition) = &branch.condition {
                    block = block.child(condition_fields(
                        model,
                        index,
                        action_index,
                        branch_index,
                        &path,
                        condition,
                        state,
                        cx,
                    ));
                }
            }
            let mut adds = div().flex().items_center().gap_2();
            for (label, else_block, slug) in
                [("+ Else if", false, "add-if"), ("+ Else", true, "add-else")]
            {
                adds = adds.child(action_button(
                    label,
                    format!("proto-conditional-{index}-{action_index}-{slug}"),
                    ProtoAction::AddBlock {
                        ids: model.targets.clone(),
                        index,
                        path: path.clone(),
                        else_block,
                    },
                    cx,
                ));
            }
            block = block.child(adds);
        }
        Action::SetVariableMode { collection, mode } => {
            let ids = model.targets.clone();
            let current = model
                .variables
                .collections
                .iter()
                .find(|candidate| candidate.id == *collection);
            block = block.child(sublabel("Collection"));
            let choices = model
                .variables
                .collections
                .iter()
                .filter_map(|candidate| {
                    let first = candidate.modes.first()?;
                    Some((
                        candidate.name.clone(),
                        ProtoAction::SetAction {
                            ids: ids.clone(),
                            index,
                            path: path.clone(),
                            action: Action::SetVariableMode {
                                collection: candidate.id.clone(),
                                mode: first.id.clone(),
                            },
                        },
                    ))
                })
                .collect();
            block = block.child(picker(
                ProtoMenu::Collection(ActionAt {
                    index,
                    path: path.clone(),
                }),
                current
                    .map(|candidate| candidate.name.clone())
                    .unwrap_or_else(|| "Choose collection".to_owned()),
                format!("proto-set-variable-mode-collection-{index}-{at}"),
                choices,
                state,
                cx,
            ));
            block = block.child(sublabel("Mode"));
            let choices = current
                .map(|candidate| {
                    candidate
                        .modes
                        .iter()
                        .map(|choice| {
                            (
                                choice.name.clone(),
                                ProtoAction::SetAction {
                                    ids: ids.clone(),
                                    index,
                                    path: path.clone(),
                                    action: Action::SetVariableMode {
                                        collection: collection.clone(),
                                        mode: choice.id.clone(),
                                    },
                                },
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let label = current
                .and_then(|candidate| candidate.modes.iter().find(|choice| &choice.id == mode))
                .map(|choice| choice.name.clone())
                .unwrap_or_else(|| "Choose mode".to_owned());
            block = block.child(picker(
                ProtoMenu::Mode(ActionAt {
                    index,
                    path: path.clone(),
                }),
                label,
                format!("proto-set-variable-mode-mode-{index}-{at}"),
                choices,
                state,
                cx,
            ));
        }
        Action::SetVariable {
            variable,
            value,
            expr,
        } => {
            let ids = model.targets.clone();
            block = block.child(sublabel("Variable"));
            let choices = model
                .variables
                .variables
                .iter()
                .map(|choice| {
                    (
                        choice.name.clone(),
                        ProtoAction::SetAction {
                            ids: ids.clone(),
                            index,
                            path: path.clone(),
                            action: Action::SetVariable {
                                variable: choice.id.clone(),
                                value: value.clone(),
                                expr: expr.clone(),
                            },
                        },
                    )
                })
                .collect();
            let label = model
                .variables
                .get_by_id(variable)
                .map(|choice| choice.name.clone())
                .unwrap_or_else(|| "Choose variable".to_owned());
            block = block.child(picker(
                ProtoMenu::Variable(ActionAt {
                    index,
                    path: path.clone(),
                }),
                label,
                format!("proto-set-variable-variable-{index}-{at}"),
                choices,
                state,
                cx,
            ));
            // The value it sets, typed in the variable's own kind.
            if let Some(choice) = model.variables.get_by_id(variable) {
                let current = figcraft_engine::proto_run::literal(choice.kind, value)
                    .unwrap_or_else(|| default_literal(choice.kind));
                let text = literal_text(&current);
                let field = ProtoField::SetVariableValue {
                    index,
                    action: action_index,
                    kind: choice.kind,
                };
                block = block.child(labeled_row(
                    "Value",
                    typed_field(
                        text.clone(),
                        format!("proto-set-variable-value-{index}-{action_index}"),
                        is_editing(state, field),
                        path.clone(),
                        ProtoDraft {
                            field,
                            text,
                            select_all: true,
                            ids: model.targets.clone(),
                            index: Some(index),
                            trigger: None,
                            variable: Some(choice.id.clone()),
                            path: path.clone(),
                        },
                        state,
                        cx,
                    ),
                ));
            }
            // A fixed value or an expression: the toggle ends the value's row.
            match expr {
                Some(expression) => {
                    let text = expression.display(&model.variables);
                    let field = ProtoField::SetVariableExpression {
                        index,
                        action: action_index,
                    };
                    block = block.child(labeled_row(
                        "Expression",
                        typed_field(
                            text.clone(),
                            format!("proto-set-variable-expression-{index}-{action_index}"),
                            is_editing(state, field),
                            path.clone(),
                            ProtoDraft {
                                variable: Some(variable.clone()),
                                field,
                                text,
                                select_all: true,
                                ids: model.targets.clone(),
                                index: Some(index),
                                trigger: None,
                                path: path.clone(),
                            },
                            state,
                            cx,
                        ),
                    ));
                    let ids = model.targets.clone();
                    block = block.child(action_button(
                        "Use a fixed value",
                        format!("proto-set-variable-fixed-{index}-{action_index}"),
                        ProtoAction::SetAction {
                            ids,
                            index,
                            path: path.clone(),
                            action: Action::SetVariable {
                                variable: variable.clone(),
                                value: value.clone(),
                                expr: None,
                            },
                        },
                        cx,
                    ));
                }
                None => {
                    let ids = model.targets.clone();
                    block = block.child(action_button(
                        "Use an expression",
                        format!("proto-set-variable-expression-toggle-{index}-{action_index}"),
                        ProtoAction::SetAction {
                            ids,
                            index,
                            path: path.clone(),
                            // It starts from the variable itself: type "+ 1" after it.
                            action: Action::SetVariable {
                                variable: variable.clone(),
                                value: value.clone(),
                                expr: Some(figcraft_doc::proto::Expr::var(variable.clone())),
                            },
                        },
                        cx,
                    ));
                }
            }
        }
        Action::Video { .. } | Action::Back | Action::CloseOverlay => {}
    }
    block.into_any_element()
}

/// The picker of the layer an action acts on.
fn destination_field<T: ProtoHost>(
    model: &ProtoModel,
    index: usize,
    path: &[usize],
    action: &Action,
    dest: NodeId,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let at = path_slug(path);
    let choices = model.destinations_for(action);
    let current = choices
        .iter()
        .find(|choice| choice.id == dest)
        .map(|choice| choice.name.clone())
        .unwrap_or_else(|| NOT_SET.to_owned());
    let menu = ProtoMenu::Destination(ActionAt {
        index,
        path: path.to_vec(),
    });
    let open = state.borrow().open.as_ref() == Some(&menu);
    let shared = Rc::clone(state);
    let control = dropdown(
        &current,
        format!("proto-interaction-destination-{index}-{at}"),
        open,
    )
    .on_click(cx.listener(move |_host, _event, _window, cx| {
        {
            let mut state = shared.borrow_mut();
            state.open = if state.open.as_ref() == Some(&menu) {
                None
            } else {
                Some(menu.clone())
            };
            state.draft = None;
        }
        cx.notify();
    }));
    let mut block = div().flex().flex_col().gap_2();
    block = block.child(sublabel(match action {
        Action::Navigate { .. } => "Destination",
        Action::ChangeTo { .. } => "Variant",
        Action::ScrollTo { .. } => "Scroll to layer",
        _ => "Overlay",
    }));
    block = block.child(control);
    if open {
        let ids = model.targets.clone();
        let mut list = menu_box();
        for choice in choices {
            let next = with_dest(action, choice.id);
            list = list.child(menu_item(
                &choice.name,
                &format!(
                    "proto-interaction-destination-option-{index}-{at}-{}",
                    choice.id.0
                ),
                ProtoAction::SetAction {
                    ids: ids.clone(),
                    index,
                    path: path.to_vec(),
                    action: next,
                },
                cx,
            ));
        }
        block = block.child(list);
    }
    block.into_any_element()
}

/// The action, pointed at another layer.
fn with_dest(action: &Action, dest: NodeId) -> Action {
    match action {
        Action::Navigate {
            preserve_scroll, ..
        } => Action::Navigate {
            dest,
            preserve_scroll: *preserve_scroll,
        },
        Action::SwapOverlay { .. } => Action::SwapOverlay { dest },
        Action::ChangeTo { .. } => Action::ChangeTo { dest },
        Action::OpenOverlay {
            position,
            close_on_outside,
            background,
            offset,
            anchor,
            ..
        } => Action::OpenOverlay {
            dest,
            position: *position,
            close_on_outside: *close_on_outside,
            background: *background,
            offset: *offset,
            anchor: *anchor,
        },
        Action::ScrollTo { offset, .. } => Action::ScrollTo {
            dest,
            offset: *offset,
        },
        other => other.clone(),
    }
}

/// The overlay action, placed somewhere else.
fn with_overlay_position(action: &Action, position: OverlayPosition) -> Action {
    match action {
        Action::OpenOverlay {
            dest,
            close_on_outside,
            background,
            offset,
            anchor,
            ..
        } => Action::OpenOverlay {
            dest: *dest,
            position,
            close_on_outside: *close_on_outside,
            background: *background,
            offset: *offset,
            anchor: *anchor,
        },
        other => other.clone(),
    }
}

/// The anchors an overlay can hang off, with their words.
const OVERLAY_ANCHORS: [(OverlayAnchor, &str); 3] = [
    (OverlayAnchor::Screen, "Whole screen"),
    (OverlayAnchor::TriggerInside, "Inside the layer"),
    (OverlayAnchor::TriggerOutside, "Outside the layer"),
];

/// The overlay action, anchored somewhere else.
fn with_overlay_anchor(action: &Action, anchor: OverlayAnchor) -> Action {
    match action {
        Action::OpenOverlay {
            dest,
            position,
            close_on_outside,
            background,
            offset,
            ..
        } => Action::OpenOverlay {
            dest: *dest,
            position: *position,
            close_on_outside: *close_on_outside,
            background: *background,
            offset: *offset,
            anchor,
        },
        other => other.clone(),
    }
}

/// The overlay action, its outside click flipped.
fn with_close_on_outside(action: &Action) -> Action {
    match action {
        Action::OpenOverlay {
            dest,
            position,
            close_on_outside,
            background,
            offset,
            anchor,
        } => Action::OpenOverlay {
            dest: *dest,
            position: *position,
            close_on_outside: !close_on_outside,
            background: *background,
            offset: *offset,
            anchor: *anchor,
        },
        other => other.clone(),
    }
}

/// How the layers scroll.
fn scroll_section<T: ProtoHost>(
    model: &ProtoModel,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let mut section = section_header("Scroll behavior", Vec::new(), false, cx);
    if model.scroll.in_frame {
        let current = match &model.scroll.position {
            Fold::One(position) => SCROLL_POSITIONS
                .iter()
                .find(|(_, candidate)| candidate == position)
                .map(|(label, _)| (*label).to_owned())
                .unwrap_or_else(|| NOT_SET.to_owned()),
            Fold::Unset => NOT_SET.to_owned(),
            Fold::Mixed => MIXED.to_owned(),
        };
        let open = state.borrow().open == Some(ProtoMenu::ScrollPosition);
        let shared = Rc::clone(state);
        let control = dropdown(&current, "proto-scroll-position".to_owned(), open).on_click(
            cx.listener(move |_host, _event, _window, cx| {
                {
                    let mut state = shared.borrow_mut();
                    state.open = if state.open == Some(ProtoMenu::ScrollPosition) {
                        None
                    } else {
                        Some(ProtoMenu::ScrollPosition)
                    };
                    state.draft = None;
                }
                cx.notify();
            }),
        );
        section = section.child(labeled_row("Position", control));
        if open {
            let ids = model.ids.clone();
            let mut list = menu_box();
            for (label, position) in SCROLL_POSITIONS {
                list = list.child(menu_item(
                    label,
                    &format!("proto-scroll-position-option-{label}"),
                    ProtoAction::Scroll {
                        ids: ids.clone(),
                        prop: ScrollProp::Position,
                        value: ScrollSetting::Position(position),
                    },
                    cx,
                ));
            }
            section = section.child(list);
        }
    }
    if model.scroll.is_frame {
        let current = match &model.scroll.overflow {
            Fold::One(overflow) => OVERFLOWS
                .iter()
                .find(|(_, candidate)| candidate == overflow)
                .map(|(label, _)| (*label).to_owned())
                .unwrap_or_else(|| NOT_SET.to_owned()),
            Fold::Unset => NOT_SET.to_owned(),
            Fold::Mixed => MIXED.to_owned(),
        };
        let open = state.borrow().open == Some(ProtoMenu::Overflow);
        let shared = Rc::clone(state);
        let control = dropdown(&current, "proto-scroll-overflow".to_owned(), open).on_click(
            cx.listener(move |_host, _event, _window, cx| {
                {
                    let mut state = shared.borrow_mut();
                    state.open = if state.open == Some(ProtoMenu::Overflow) {
                        None
                    } else {
                        Some(ProtoMenu::Overflow)
                    };
                    state.draft = None;
                }
                cx.notify();
            }),
        );
        section = section.child(labeled_row("Overflow", control));
        if open {
            let ids = model.ids.clone();
            let mut list = menu_box();
            for (label, overflow) in OVERFLOWS {
                list = list.child(menu_item(
                    label,
                    &format!("proto-scroll-overflow-option-{label}"),
                    ProtoAction::Scroll {
                        ids: ids.clone(),
                        prop: ScrollProp::Overflow,
                        value: ScrollSetting::Overflow(overflow),
                    },
                    cx,
                ));
            }
            section = section.child(list);
        }
    }
    section
}

/// The prototype's settings: the device, the colours, the size, the
/// background and whether the frame is resized to the screen.
fn settings_section<T: ProtoHost>(
    model: &ProtoModel,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let settings = model.settings.clone();
    let mut section = section_header(
        "Prototype settings",
        vec![(
            "▣".to_owned(),
            "proto-preview".to_owned(),
            ProtoAction::Preview { start: None },
        )],
        false,
        cx,
    );

    // The device.
    section = section.child(sublabel("Device"));
    let open = state.borrow().open == Some(ProtoMenu::Device);
    let shared = Rc::clone(state);
    let control = dropdown(&settings.device, "proto-device".to_owned(), open).on_click(
        cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                state.open = if state.open == Some(ProtoMenu::Device) {
                    None
                } else {
                    Some(ProtoMenu::Device)
                };
                state.draft = None;
            }
            cx.notify();
        }),
    );
    // Phones and tablets turn: a toggle beside the device picker.
    let mut device_row = div().flex().items_center().gap_2().child(control);
    if settings.model().is_some_and(|device| device.rotates) {
        let rotation = if settings.landscape() {
            DeviceRotation::Portrait
        } else {
            DeviceRotation::Landscape
        };
        device_row = device_row.child(action_button(
            "⟳",
            "proto-device-rotate".to_owned(),
            ProtoAction::Settings {
                edit: SettingsEdit {
                    rotation: Some(rotation),
                    ..SettingsEdit::default()
                },
            },
            cx,
        ));
    }
    section = section.child(device_row);
    if open {
        let mut list = menu_box();
        list = list.child(menu_item(
            "None",
            "proto-device-option-None",
            ProtoAction::Settings {
                edit: SettingsEdit {
                    device: Some("None".to_owned()),
                    ..SettingsEdit::default()
                },
            },
            cx,
        ));
        list = list.child(div().h(px(1.0)).bg(rgb(theme::BORDER_SOFT)));
        for device in PrototypeSettings::DEVICES {
            list = list.child(menu_item(
                device.name,
                &format!("proto-device-option-{}", device.name),
                ProtoAction::Settings {
                    edit: SettingsEdit {
                        device: Some(device.name.to_owned()),
                        ..SettingsEdit::default()
                    },
                },
                cx,
            ));
        }
        list = list.child(div().h(px(1.0)).bg(rgb(theme::BORDER_SOFT)));
        list = list.child(menu_item(
            PrototypeSettings::CUSTOM_DEVICE,
            "proto-device-option-custom",
            ProtoAction::Settings {
                edit: SettingsEdit {
                    device: Some(PrototypeSettings::CUSTOM_DEVICE.to_owned()),
                    ..SettingsEdit::default()
                },
            },
            cx,
        ));
        section = section.child(list);
    }

    // The device's colours, and the custom size.
    if let Some(device) = settings.model() {
        if !device.colors.is_empty() {
            section = section.child(sublabel("Color"));
            let open = state.borrow().open == Some(ProtoMenu::DeviceColor);
            let current = settings.device_color();
            let shown = current.map_or(String::new(), |color| color.name.to_owned());
            let shared = Rc::clone(state);
            let control = dropdown(&shown, "proto-device-color".to_owned(), open).on_click(
                cx.listener(move |_host, _event, _window, cx| {
                    {
                        let mut state = shared.borrow_mut();
                        state.open = if state.open == Some(ProtoMenu::DeviceColor) {
                            None
                        } else {
                            Some(ProtoMenu::DeviceColor)
                        };
                        state.draft = None;
                    }
                    cx.notify();
                }),
            );
            section = section.child(control);
            if open {
                let mut list = menu_box();
                for color in device.colors {
                    list = list.child(menu_item(
                        color.name,
                        &format!("proto-device-color-option-{}", color.name),
                        ProtoAction::Settings {
                            edit: SettingsEdit {
                                color: Some(color.name.to_owned()),
                                ..SettingsEdit::default()
                            },
                        },
                        cx,
                    ));
                }
                section = section.child(list);
            }
        }
        if settings.device == PrototypeSettings::CUSTOM_DEVICE {
            section = section.child(sublabel("Size"));
            let width = device.width.to_string();
            let height = device.height.to_string();
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(field_row(
                        "W",
                        &width,
                        "proto-device-width".to_owned(),
                        ProtoField::DeviceWidth,
                        width.clone(),
                        model.ids.clone(),
                        0,
                        None,
                        Vec::new(),
                        state,
                        cx,
                    )))
                    .child(div().flex_1().child(field_row(
                        "H",
                        &height,
                        "proto-device-height".to_owned(),
                        ProtoField::DeviceHeight,
                        height.clone(),
                        model.ids.clone(),
                        0,
                        None,
                        Vec::new(),
                        state,
                        cx,
                    )))
                    .child(action_button(
                        "⇄",
                        "proto-device-swap".to_owned(),
                        ProtoAction::Settings {
                            edit: SettingsEdit {
                                width: Some(device.height),
                                height: Some(device.width),
                                ..SettingsEdit::default()
                            },
                        },
                        cx,
                    )),
            );
        }
    }

    // Whether the presented frame is resized to the screen.
    section = section.child(checkbox_row(
        "Responsive",
        settings.responsive,
        "proto-responsive",
        ProtoAction::Settings {
            edit: SettingsEdit {
                responsive: Some(!settings.responsive),
                ..SettingsEdit::default()
            },
        },
        cx,
    ));

    // The background.
    section = section.child(sublabel("Background"));
    let background = settings.background.to_css_hex();
    let editing = is_editing(state, ProtoField::Background);
    let shown = match state.borrow().draft.as_ref() {
        Some(draft) if draft.field == ProtoField::Background => format!("{}|", draft.text),
        _ => background.clone(),
    };
    let draft = ProtoDraft {
        variable: None,
        field: ProtoField::Background,
        text: background,
        select_all: true,
        ids: model.ids.clone(),
        index: None,
        trigger: None,
        path: Vec::new(),
    };
    let shared = Rc::clone(state);
    section = section.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(swatch(settings.background))
            .child(
                div()
                    .id("proto-background")
                    .debug_selector(|| "proto-background".to_owned())
                    .flex_1()
                    .text_xs()
                    .text_color(rgb(if editing {
                        theme::tokens_now().text
                    } else {
                        theme::tokens_now().text_secondary
                    }))
                    .border_1()
                    .border_color(rgb(if editing {
                        theme::tokens_now().accent
                    } else {
                        theme::BORDER_SOFT
                    }))
                    .rounded_sm()
                    .px(px(6.0))
                    .py(px(4.0))
                    .cursor_pointer()
                    .child(shown)
                    .on_click(cx.listener(move |_host, _event, _window, cx| {
                        {
                            let mut state = shared.borrow_mut();
                            state.open = None;
                            state.draft = Some(draft.clone());
                        }
                        cx.notify();
                    })),
            ),
    );
    section
}

// ── The chrome ──────────────────────────────────────────────────────────────

/// A section's header: its name, and the actions that belong to the section
/// as a whole.
///
/// `dim` greys the title, as figcraft greys the title of a section that holds
/// nothing yet.
fn section_header<T: ProtoHost>(
    title: &str,
    actions: Vec<(String, String, ProtoAction)>,
    dim: bool,
    cx: &mut Context<T>,
) -> Div {
    let mut right = div().flex().items_center().gap_2();
    for (label, selector, action) in actions {
        right = right.child(action_button(&label, selector, action, cx));
    }
    section_header_with(title, right, dim)
}

/// A section's header with its right-hand controls already built.
fn section_header_with(title: &str, right: Div, dim: bool) -> Div {
    div().flex().flex_col().gap_2().child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(if dim {
                        theme::tokens_now().text_secondary
                    } else {
                        theme::tokens_now().text
                    }))
                    .child(title.to_owned()),
            )
            .child(right),
    )
}

/// The button that opens the kind menu for a new action at `path`.
fn add_action_button<T: ProtoHost>(
    selector: String,
    index: usize,
    path: Vec<usize>,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let menu = ProtoMenu::AddAction { index };
    let open = state.borrow().open.as_ref() == Some(&menu);
    let shared = Rc::clone(state);
    let debug = selector.clone();
    div()
        .id(SharedString::from(selector))
        .debug_selector(move || debug.clone())
        .px(px(6.0))
        .py(px(3.0))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child("+ Action")
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            let mut state = shared.borrow_mut();
            state.add_path = path.clone();
            state.open = if open { None } else { Some(menu.clone()) };
            state.draft = None;
            cx.notify();
        }))
        .into_any_element()
}

/// The value a literal field starts at when the action has none of its kind.
fn default_literal(kind: figcraft_doc::VariableType) -> figcraft_doc::VariableValue {
    use figcraft_doc::{VariableType as K, VariableValue as V};
    match kind {
        K::Color => V::Color(figcraft_doc::color::Color::from_rgb8_const(0, 0, 0)),
        K::Number => V::Number(0.0),
        K::String => V::String(String::new()),
        K::Boolean => V::Boolean(false),
        K::Easing => V::Easing(figcraft_doc::proto::Easing::Linear),
    }
}

/// A variable value as a field shows it.
fn literal_text(value: &figcraft_doc::VariableValue) -> String {
    use figcraft_doc::VariableValue as V;
    match value {
        V::Color(color) => color.to_hex(),
        V::Number(number) => figcraft_doc::trim_num(*number),
        V::String(text) => text.clone(),
        V::Boolean(flag) => flag.to_string(),
        V::Easing(easing) => easing.label().to_owned(),
        V::Alias(target) => target.clone(),
        V::ColorAlpha { .. } | V::ColorMix { .. } => String::new(),
    }
}

/// The value `text` means in `kind`, if it means one.
fn parse_literal(
    kind: figcraft_doc::VariableType,
    text: &str,
) -> Option<figcraft_doc::VariableValue> {
    use figcraft_doc::{VariableType as K, VariableValue as V};
    Some(match kind {
        K::Color => V::Color(figcraft_doc::color::Color::from_hex_or_name(text)?),
        K::Number => V::Number(text.parse::<f64>().ok().filter(|n| n.is_finite())?),
        K::String => V::String(text.to_owned()),
        K::Boolean => V::Boolean(match text {
            "true" => true,
            "false" => false,
            _ => return None,
        }),
        // An easing is picked, not typed.
        K::Easing => return None,
    })
}

/// A dropdown and its menu: `choices` are what it offers, each with the action it runs.
fn picker<T: ProtoHost>(
    menu: ProtoMenu,
    label: String,
    selector: String,
    choices: Vec<(String, ProtoAction)>,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let open = state.borrow().open.as_ref() == Some(&menu);
    let shared = Rc::clone(state);
    let mut out =
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                dropdown(&label, selector.clone(), open).on_click(cx.listener(
                    move |_host, _event, _window, cx| {
                        let mut state = shared.borrow_mut();
                        state.open = if state.open.as_ref() == Some(&menu) {
                            None
                        } else {
                            Some(menu.clone())
                        };
                        state.draft = None;
                        cx.notify();
                    },
                )),
            );
    if open {
        let mut list = menu_box();
        for (choice, action) in choices {
            list = list.child(menu_item(
                &choice,
                &format!("{selector}-option-{choice}"),
                action,
                cx,
            ));
        }
        out = out.child(list);
    }
    out.into_any_element()
}

/// A block's condition: the builder when it can compose the condition, and the
/// text field that writes anything else.
#[allow(clippy::too_many_arguments)]
fn condition_fields<T: ProtoHost>(
    model: &ProtoModel,
    index: usize,
    action_index: usize,
    block_index: usize,
    path: &[usize],
    condition: &Expr,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let at = ConditionAt {
        index,
        path: path.to_vec(),
        block: block_index,
    };
    match condition_draft(condition) {
        Some(draft) => condition_builder(model, &at, &draft, state, cx),
        None => {
            let field = ProtoField::Condition {
                index,
                action: action_index,
                block: block_index,
            };
            let text = condition.display(&model.variables);
            labeled_row(
                "Condition",
                typed_field(
                    text.clone(),
                    format!(
                        "proto-conditional-{}-condition-{block_index}",
                        path_slug(path)
                    ),
                    is_editing(state, field),
                    path.to_vec(),
                    ProtoDraft {
                        variable: None,
                        field,
                        text,
                        select_all: true,
                        ids: model.targets.clone(),
                        index: Some(index),
                        trigger: None,
                        path: Vec::new(),
                    },
                    state,
                    cx,
                ),
            )
            .into_any_element()
        }
    }
}

/// The condition as a variable, an operator and a value, each its own control.
fn condition_builder<T: ProtoHost>(
    model: &ProtoModel,
    at: &ConditionAt,
    draft: &ConditionDraft,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let slug = path_slug(&at.path);
    let mut row = div().flex().items_center().gap_1();
    // The variable tested.
    let variable_label = model
        .variables
        .get_by_id(&draft.variable)
        .map(|variable| variable.name.clone())
        .unwrap_or_else(|| draft.variable.clone());
    let choices = model
        .variables
        .variables
        .iter()
        .map(|variable| {
            (
                variable.name.clone(),
                ProtoAction::SetConditionExpr {
                    ids: model.targets.clone(),
                    index: at.index,
                    path: at.path.clone(),
                    block: at.block,
                    condition: ConditionDraft {
                        variable: variable.id.clone(),
                        op: draft.op,
                        value: draft.value.clone(),
                    }
                    .expr(),
                },
            )
        })
        .collect();
    row = row.child(picker(
        ProtoMenu::ConditionVariable(at.clone()),
        variable_label,
        format!("proto-conditional-{slug}-condition-variable-{}", at.block),
        choices,
        state,
        cx,
    ));
    // The operator.
    let choices = CONDITION_OPS
        .iter()
        .map(|op| {
            (
                op.symbol().to_owned(),
                ProtoAction::SetConditionExpr {
                    ids: model.targets.clone(),
                    index: at.index,
                    path: at.path.clone(),
                    block: at.block,
                    condition: ConditionDraft {
                        variable: draft.variable.clone(),
                        op: *op,
                        value: draft.value.clone(),
                    }
                    .expr(),
                },
            )
        })
        .collect();
    row = row.child(picker(
        ProtoMenu::ConditionOp(at.clone()),
        draft.op.symbol().to_owned(),
        format!("proto-conditional-{slug}-condition-op-{}", at.block),
        choices,
        state,
        cx,
    ));
    // The value, typed in its own kind.
    if let Some(kind) = literal_kind(&draft.value) {
        let field = ProtoField::ConditionValue {
            index: at.index,
            action: at.path.last().copied().unwrap_or(0),
            block: at.block,
            op: draft.op,
            kind,
        };
        let text = literal_text(&draft.value);
        row = row.child(typed_field(
            text.clone(),
            format!("proto-conditional-{slug}-condition-value-{}", at.block),
            is_editing(state, field),
            at.path.clone(),
            ProtoDraft {
                variable: Some(draft.variable.clone()),
                field,
                text,
                select_all: true,
                ids: model.targets.clone(),
                index: Some(at.index),
                trigger: None,
                path: Vec::new(),
            },
            state,
            cx,
        ));
    }
    row.into_any_element()
}

/// A small button that runs a change.
fn action_button<T: ProtoHost>(
    label: &str,
    selector: String,
    action: ProtoAction,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    action_button_look(label, &selector).on_click(cx.listener(move |host, _event, _window, cx| {
        host.run_proto_action(action.clone(), cx);
    }))
}

/// The look of a small button that runs a change.
fn action_button_look(label: &str, selector: &str) -> Stateful<Div> {
    let debug = selector.to_owned();
    div()
        .id(SharedString::from(selector.to_owned()))
        .debug_selector(move || debug.clone())
        .flex()
        .items_center()
        .justify_center()
        .px(px(6.0))
        .py(px(2.0))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(label.to_owned())
}

/// A control that opens a menu: the value, and a chevron.
fn dropdown(label: &str, selector: String, open: bool) -> Stateful<Div> {
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .w_full()
        .px(px(8.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(if open {
            theme::tokens_now().accent
        } else {
            theme::BORDER_SOFT
        }))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .child(label.to_owned())
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("▾"),
        )
}

/// The look of one menu choice: its name and its selector.
fn menu_choice(label: &str, selector: &str) -> Stateful<Div> {
    let selector = selector.to_owned();
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .px(px(6.0))
        .py(px(5.0))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(label.to_owned())
}

/// One choice in a menu.
fn menu_item<T: ProtoHost>(
    label: &str,
    selector: &str,
    action: ProtoAction,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    menu_choice(label, selector).on_click(cx.listener(move |host, _event, _window, cx| {
        host.run_proto_action(action.clone(), cx);
    }))
}

/// One easing in the easing menu: it changes the interaction's easing and
/// starts the curve preview over, so the curve that is shown is the one that
/// plays.
fn easing_item<T: ProtoHost>(
    label: &str,
    selector: &str,
    index: usize,
    easing: Easing,
    ids: Vec<NodeId>,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let shared = Rc::clone(state);
    menu_choice(label, selector).on_click(cx.listener(move |host, _event, _window, cx| {
        shared.borrow_mut().curve = Some((index, std::time::Instant::now()));
        host.run_proto_action(
            ProtoAction::PatchInteraction {
                ids: ids.clone(),
                index,
                patch: json!({ "easing": serde_json::to_value(easing).unwrap_or(Value::Null) }),
            },
            cx,
        );
    }))
}

/// The box every menu is drawn in.
fn menu_box() -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
}

/// A label above a row.
fn sublabel(text: &str) -> Div {
    div()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text.to_owned())
}

/// A row: a name on the left and a control on the right.
fn labeled_row(label: &str, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(label.to_owned()),
        )
        .child(control)
}

/// A checkbox with its name.
fn checkbox_row<T: ProtoHost>(
    label: &str,
    value: bool,
    selector: &str,
    action: ProtoAction,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let selector = selector.to_owned();
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .child(
            div()
                .size(px(12.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(theme::tokens_now().border))
                .bg(rgb(if value {
                    theme::tokens_now().accent
                } else {
                    theme::tokens_now().bg
                }))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(theme::tokens_now().bg))
                .child(if value { "✓" } else { "" }),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(label.to_owned()),
        )
        .on_click(cx.listener(move |host, _event, _window, cx| {
            host.run_proto_action(action.clone(), cx);
        }))
}

/// A colour as a swatch.
fn swatch(color: Color) -> Div {
    let [r, g, b, a] = color.to_rgba8();
    let packed = (u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | u32::from(a);
    div()
        .size(px(16.0))
        .rounded_sm()
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .bg(rgba(packed))
}

/// A typed field: the value, and a caret while it is being typed.
fn typed_field<T: ProtoHost>(
    value: String,
    selector: String,
    editing: bool,
    path: Vec<usize>,
    draft: ProtoDraft,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let draft = ProtoDraft { path, ..draft };
    let shown = match state.borrow().draft.as_ref() {
        // A key trigger's field captures the next key: there is no buffer to
        // show and no caret, only the prompt.
        Some(current)
            if current.field == draft.field && matches!(current.field, ProtoField::Key(_)) =>
        {
            "Press a key…".to_owned()
        }
        Some(current) if current.field == draft.field => format!("{}|", current.text),
        _ => value,
    };
    let shared = Rc::clone(state);
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .flex_1()
        .text_xs()
        .text_color(rgb(if editing {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_secondary
        }))
        .border_1()
        .border_color(rgb(if editing {
            theme::tokens_now().accent
        } else {
            theme::BORDER_SOFT
        }))
        .rounded_sm()
        .px(px(6.0))
        .py(px(4.0))
        .cursor_pointer()
        .child(shown)
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            {
                let mut state = shared.borrow_mut();
                state.open = None;
                state.draft = Some(draft.clone());
            }
            cx.notify();
        }))
}

/// A row with a name and a typed value.
#[allow(clippy::too_many_arguments)]
fn field_row<T: ProtoHost>(
    label: &str,
    value: &str,
    selector: String,
    field: ProtoField,
    text: String,
    ids: Vec<NodeId>,
    index: usize,
    trigger: Option<Trigger>,
    path: Vec<usize>,
    state: &Rc<RefCell<ProtoPanelState>>,
    cx: &mut Context<T>,
) -> Div {
    let editing = is_editing(state, field);
    let draft = ProtoDraft {
        variable: None,
        field,
        text,
        select_all: true,
        ids,
        index: Some(index),
        trigger,
        path: path.clone(),
    };
    labeled_row(
        label,
        typed_field(value.to_owned(), selector, editing, path, draft, state, cx),
    )
}

/// Whether a field is being typed into.
fn is_editing(state: &Rc<RefCell<ProtoPanelState>>, field: ProtoField) -> bool {
    state
        .borrow()
        .draft
        .as_ref()
        .is_some_and(|draft| draft.field == field)
}

/// A line of text under a control.
fn note(text: &str) -> Div {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text.to_owned())
}

/// A rule between two parts of the panel.
fn separator() -> Div {
    div().h(px(1.0)).bg(rgb(theme::BORDER_SOFT))
}

// ═══════════════════════════════════════════════════════════════════════════
// The prototype mode: the connections on the canvas
// ═══════════════════════════════════════════════════════════════════════════

/// Radius of the "+" handle a selected layer shows, in logical pixels.
const HANDLE_R: f32 = 7.0;

/// One drawn connection: a layer, and the frame it acts on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProtoConnection {
    /// The layer the connection starts at.
    pub source: NodeId,
    /// Which of the layer's interactions the connection is.
    pub index: usize,
    /// The frame the connection ends at.
    pub dest: NodeId,
    /// The curve's four control points, in window pixels.
    pub points: [GPoint<f32>; 4],
    /// The destination's bounds, in window pixels.
    pub dest_bounds: Bounds<Pixels>,
}

/// The connections the page's layers hold.
///
/// The layers with interactions, in tree order, and for each of them the
/// interactions that point at another layer on the same page. A connection to
/// another page is not drawn: it has no place to point at.
pub fn proto_connections(
    doc: &Document,
    page: NodeId,
    view: &ViewState,
    viewport: Viewport,
) -> Vec<ProtoConnection> {
    let mut out = Vec::new();
    for id in doc.subtree(page) {
        let Some(node) = doc.node(id) else {
            continue;
        };
        if node.interactions.is_empty() {
            continue;
        }
        let Some(from) = doc.world_bounds(id) else {
            continue;
        };
        for (index, interaction) in node.interactions.iter().enumerate() {
            let Some(dest) =
                figcraft_doc::proto::walk(&interaction.actions).find_map(|action| action.dest())
            else {
                continue;
            };
            if doc.page_of(dest) != Some(page) {
                continue;
            }
            let Some(to) = doc.world_bounds(dest) else {
                continue;
            };
            out.push(ProtoConnection {
                source: id,
                index,
                dest,
                points: curve_between(from, to, view, viewport),
                dest_bounds: screen_bounds(to, view, viewport),
            });
        }
    }
    out
}

/// The curve from `a` to `b`: it leaves the side facing the destination.
///
/// figcraft's shape, in page space: a cubic whose two control points sit
/// halfway to the destination and no closer than 40 points.
fn curve_between(
    a: figcraft_geom::Rect,
    b: figcraft_geom::Rect,
    view: &ViewState,
    viewport: Viewport,
) -> [GPoint<f32>; 4] {
    let right = (b.x0 + b.x1) / 2.0 >= (a.x0 + a.x1) / 2.0;
    let (p0, p3) = if right {
        (
            GPoint {
                x: a.x1,
                y: (a.y0 + a.y1) / 2.0,
            },
            GPoint {
                x: b.x0,
                y: (b.y0 + b.y1) / 2.0,
            },
        )
    } else {
        (
            GPoint {
                x: a.x0,
                y: (a.y0 + a.y1) / 2.0,
            },
            GPoint {
                x: b.x1,
                y: (b.y0 + b.y1) / 2.0,
            },
        )
    };
    let s = if right { 1.0 } else { -1.0 };
    let dx = ((p3.x - p0.x).abs() * 0.5).max(40.0) * s;
    [
        page_to_screen(view, viewport, p0.x, p0.y),
        page_to_screen(view, viewport, p0.x + dx, p0.y),
        page_to_screen(view, viewport, p3.x - dx, p3.y),
        page_to_screen(view, viewport, p3.x, p3.y),
    ]
}

/// A page rect in window pixels.
fn screen_bounds(
    rect: figcraft_geom::Rect,
    view: &ViewState,
    viewport: Viewport,
) -> Bounds<Pixels> {
    let a = page_to_screen(view, viewport, rect.x0, rect.y0);
    let b = page_to_screen(view, viewport, rect.x1, rect.y1);
    Bounds::new(
        gpui::point(px(a.x.min(b.x)), px(a.y.min(b.y))),
        gpui::size(px((a.x - b.x).abs()), px((a.y - b.y).abs())),
    )
}

/// A page point in window pixels.
fn page_to_screen(view: &ViewState, viewport: Viewport, x: f64, y: f64) -> GPoint<f32> {
    crate::engine::canvas::page_to_screen(view, viewport, x, y)
}

/// The connection a pointer at `at` is over, if any.
///
/// The nearest one within five points, so a click on a crossing picks the
/// closest line rather than the first one drawn.
pub fn connection_at(connections: &[ProtoConnection], at: GPoint<f32>) -> Option<(NodeId, usize)> {
    connections
        .iter()
        .map(|connection| (connection, bezier_distance(&connection.points, at)))
        .filter(|(_, distance)| *distance < 5.0)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(connection, _)| (connection.source, connection.index))
}

/// The distance from `q` to a cubic, sampled.
fn bezier_distance(points: &[GPoint<f32>; 4], q: GPoint<f32>) -> f32 {
    let mut best = f32::INFINITY;
    let mut previous = points[0];
    for step in 1..=32 {
        let current = bezier(points, step as f32 / 32.0);
        best = best.min(segment_distance(previous, current, q));
        previous = current;
    }
    best
}

/// A point on a cubic.
fn bezier(points: &[GPoint<f32>; 4], t: f32) -> GPoint<f32> {
    let u = 1.0 - t;
    let w = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    GPoint {
        x: w[0] * points[0].x + w[1] * points[1].x + w[2] * points[2].x + w[3] * points[3].x,
        y: w[0] * points[0].y + w[1] * points[1].y + w[2] * points[2].y + w[3] * points[3].y,
    }
}

/// The distance from `q` to the segment `a`-`b`.
fn segment_distance(a: GPoint<f32>, b: GPoint<f32>, q: GPoint<f32>) -> f32 {
    let ab = GPoint {
        x: b.x - a.x,
        y: b.y - a.y,
    };
    let length = ab.x * ab.x + ab.y * ab.y;
    let t = if length > 0.0 {
        (((q.x - a.x) * ab.x + (q.y - a.y) * ab.y) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let dx = a.x + ab.x * t - q.x;
    let dy = a.y + ab.y * t - q.y;
    (dx * dx + dy * dy).sqrt()
}

/// Draw the prototype's connections, and the handles a selected layer shows.
///
/// The canvas's hook: it is called when the Prototype tab is open, and it
/// paints the noodles from the layers that have interactions to the frames
/// they act on. The connections of the selected layers are drawn in the accent
/// colour and the others are drawn faintly, so a selection reads at a glance.
///
/// Returns how many connections were drawn, so a caller can tell an empty
/// prototype from one that was not drawn.
pub fn paint_proto_connections(
    window: &mut Window,
    view: &ViewState,
    viewport: Viewport,
    doc: &Document,
    page: NodeId,
    selection: &[NodeId],
    palette: &Palette,
) -> usize {
    let connections = proto_connections(doc, page, view, viewport);
    for connection in &connections {
        let selected = selection.contains(&connection.source);
        let colour = if selected {
            palette.accent
        } else {
            palette.accent.alpha(0.55)
        };
        let width = if selected { 2.0 } else { 1.5 };
        // The destination is outlined, so the frame the connection acts on
        // reads as the target.
        if selected {
            stroke_rect(
                window,
                connection.dest_bounds,
                1.0,
                palette.accent.alpha(0.7),
            );
        }
        cubic(window, &connection.points, width, colour);
        // The dot the connection starts at.
        circle(
            window,
            connection.points[0],
            3.5,
            colour,
            Some(palette.white),
        );
        arrow(window, &connection.points, colour);
    }
    // The "+" handles: the way a new connection is dragged out.
    for centre in handles(doc, view, viewport, selection) {
        plus_handle(window, centre, palette);
    }
    connections.len()
}

/// The centres of the selected layers' handles: the right edge of each,
/// vertically centred.
fn handles(
    doc: &Document,
    view: &ViewState,
    viewport: Viewport,
    selection: &[NodeId],
) -> Vec<GPoint<f32>> {
    selection
        .iter()
        .take(32)
        .filter(|id| doc.node(**id).is_some_and(|node| !node.is_page()))
        .filter_map(|id| {
            let bounds = doc.world_bounds(*id)?;
            let centre = page_to_screen(view, viewport, bounds.x1, (bounds.y0 + bounds.y1) / 2.0);
            Some(GPoint {
                x: centre.x + HANDLE_R + 4.0,
                y: centre.y,
            })
        })
        .collect()
}

/// A cubic curve through four window points, stroked.
fn cubic(window: &mut Window, points: &[GPoint<f32>; 4], width: f32, colour: Hsla) {
    let mut builder = PathBuilder::stroke(px(width));
    builder.move_to(px_point(points[0]));
    builder.cubic_bezier_to(
        px_point(points[3]),
        px_point(points[1]),
        px_point(points[2]),
    );
    if let Ok(built) = builder.build() {
        window.paint_path(built, colour);
    }
}

/// The arrow head at the end of a connection.
fn arrow(window: &mut Window, points: &[GPoint<f32>; 4], colour: Hsla) {
    let tip = points[3];
    let before = bezier(points, 0.9);
    let mut direction = GPoint {
        x: tip.x - before.x,
        y: tip.y - before.y,
    };
    let length = (direction.x * direction.x + direction.y * direction.y).sqrt();
    if !length.is_finite() || length <= 0.5 {
        direction = GPoint { x: 1.0, y: 0.0 };
    } else {
        direction.x /= length;
        direction.y /= length;
    }
    let normal = GPoint {
        x: -direction.y,
        y: direction.x,
    };
    let a = GPoint {
        x: tip.x - direction.x * 8.0 + normal.x * 4.5,
        y: tip.y - direction.y * 8.0 + normal.y * 4.5,
    };
    let b = GPoint {
        x: tip.x - direction.x * 8.0 - normal.x * 4.5,
        y: tip.y - direction.y * 8.0 - normal.y * 4.5,
    };
    let mut builder = PathBuilder::fill();
    builder.add_polygon(
        &[
            gpui::point(px(tip.x), px(tip.y)),
            gpui::point(px(a.x), px(a.y)),
            gpui::point(px(b.x), px(b.y)),
        ],
        true,
    );
    if let Ok(built) = builder.build() {
        window.paint_path(built, colour);
    }
}

/// A circle, filled, with a ring of another colour.
fn circle(window: &mut Window, at: GPoint<f32>, radius: f32, colour: Hsla, ring: Option<Hsla>) {
    let mut builder = PathBuilder::fill();
    circle_path(&mut builder, px(at.x), px(at.y), px(radius));
    if let Ok(built) = builder.build() {
        window.paint_path(built, colour);
    }
    if let Some(ring) = ring {
        let mut builder = PathBuilder::stroke(px(1.0));
        circle_path(&mut builder, px(at.x), px(at.y), px(radius));
        if let Ok(built) = builder.build() {
            window.paint_path(built, ring);
        }
    }
}

/// A full circle as two half-arcs, the only circle GPUI's path builder can
/// express.
fn circle_path(builder: &mut PathBuilder, x: Pixels, y: Pixels, r: Pixels) {
    builder.move_to(gpui::point(x + r, y));
    builder.arc_to(
        gpui::point(r, r),
        px(0.0),
        false,
        true,
        gpui::point(x - r, y),
    );
    builder.arc_to(
        gpui::point(r, r),
        px(0.0),
        false,
        true,
        gpui::point(x + r, y),
    );
    builder.close();
}

/// The "+" handle a selected layer shows.
fn plus_handle(window: &mut Window, centre: GPoint<f32>, palette: &Palette) {
    let mut builder = PathBuilder::fill();
    circle_path(&mut builder, px(centre.x), px(centre.y), px(HANDLE_R));
    if let Ok(built) = builder.build() {
        window.paint_path(built, palette.accent);
    }
    let mut builder = PathBuilder::stroke(px(1.5));
    circle_path(&mut builder, px(centre.x), px(centre.y), px(HANDLE_R));
    if let Ok(built) = builder.build() {
        window.paint_path(built, palette.white);
    }
    let mut builder = PathBuilder::stroke(px(1.5));
    builder.move_to(gpui::point(px(centre.x - 3.5), px(centre.y)));
    builder.line_to(gpui::point(px(centre.x + 3.5), px(centre.y)));
    builder.move_to(gpui::point(px(centre.x), px(centre.y - 3.5)));
    builder.line_to(gpui::point(px(centre.x), px(centre.y + 3.5)));
    if let Ok(built) = builder.build() {
        window.paint_path(built, palette.white);
    }
}

/// A rectangle's outline.
fn stroke_rect(window: &mut Window, bounds: Bounds<Pixels>, width: f32, colour: Hsla) {
    if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
        return;
    }
    let mut builder = PathBuilder::stroke(px(width));
    let a = bounds.origin;
    let b = bounds.bottom_right();
    builder.move_to(gpui::point(a.x, a.y));
    builder.line_to(gpui::point(b.x, a.y));
    builder.line_to(gpui::point(b.x, b.y));
    builder.line_to(gpui::point(a.x, b.y));
    builder.close();
    if let Ok(built) = builder.build() {
        window.paint_path(built, colour);
    }
}

/// A window point as a GPUI point.
fn px_point(at: GPoint<f32>) -> GPoint<Pixels> {
    gpui::point(px(at.x), px(at.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::NodeKind;
    use figcraft_engine::Session;
    use gpui::{point, size, IntoElement, Render, TestAppContext, Window};

    // ── The fixture ──────────────────────────────────────────────────────────

    /// A document with two frames and a button in the first.
    ///
    /// The engine's own commands make the prototype, so the tests are looking
    /// at a document an editor would really hold rather than one assembled by
    /// hand.
    struct Fixture {
        session: Session,
        page: NodeId,
        first: NodeId,
        second: NodeId,
        button: NodeId,
    }

    fn fixture() -> Fixture {
        let mut doc = Document::new("Project");
        let page = doc.pages[0];
        let first = doc
            .create(page, NodeKind::Frame, "First", 0.0, 0.0, 320.0, 200.0)
            .expect("a frame");
        let second = doc
            .create(page, NodeKind::Frame, "Second", 400.0, 0.0, 320.0, 200.0)
            .expect("a frame");
        let button = doc
            .create(first, NodeKind::Rectangle, "Button", 10.0, 10.0, 80.0, 30.0)
            .expect("a rectangle");
        Fixture {
            session: Session::with_document(doc),
            page,
            first,
            second,
            button,
        }
    }

    /// The id a command made, as the engine's own node id.
    fn created_id(result: &Value) -> NodeId {
        NodeId(result["id"].as_u64().expect("the command made a node"))
    }

    /// A debug selector that lives as long as the test.
    fn selector(text: String) -> &'static str {
        Box::leak(text.into_boxed_str()) as &'static str
    }

    impl Fixture {
        /// The button navigates to the second frame when it is clicked.
        fn with_navigation(&mut self) -> &mut Self {
            self.session
                .execute(
                    "proto.interaction.add",
                    &json!({
                        "ids": [self.button],
                        "trigger": { "type": "onClick" },
                        "action": { "type": "navigate", "dest": self.second },
                    }),
                )
                .expect("the button gets an interaction");
            self
        }

        /// The first frame starts a flow.
        fn with_flow(&mut self) -> &mut Self {
            self.session
                .execute("proto.flow.add", &json!({ "start": self.first }))
                .expect("the first frame starts a flow");
            self
        }

        /// The button's interaction animates: a dissolve, so the timing
        /// controls (which an instant transition hides) are drawn.
        fn with_dissolve(&mut self) -> &mut Self {
            self.session
                .execute(
                    "proto.interaction.set",
                    &json!({
                        "ids": [self.button],
                        "index": 0,
                        "transition": { "type": "dissolve" },
                    }),
                )
                .expect("the interaction animates");
            self
        }

        fn doc(&self) -> Document {
            self.session.doc().expect("a document").clone()
        }
    }

    // ── Reading the engine's model ──────────────────────────────────────────

    #[test]
    fn the_model_reads_the_engines_interactions_and_flows() {
        let mut fixture = fixture();
        fixture.with_navigation().with_flow();
        let doc = fixture.doc();

        // The selected layer's interaction, as the panel shows it.
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        assert_eq!(model.count, Fold::One(1), "the layer holds one interaction");
        assert_eq!(model.interactions.len(), 1);
        assert_eq!(
            model.interactions[0].trigger,
            Fold::One("On click".to_owned()),
            "the trigger is the engine's own, in figcraft's words"
        );
        assert_eq!(
            model.interactions[0].summary,
            Fold::One("Navigate to Second".to_owned()),
            "and the action names the frame it goes to"
        );

        // The page's flows, which the empty state shows.
        let empty = ProtoModel::read(&doc, fixture.page, &[]);
        assert!(!empty.has_selection, "nothing is selected");
        assert_eq!(empty.flows.len(), 1, "the page has one flow");
        assert_eq!(empty.flows[0].name, "Flow 1", "the engine names it");
        assert_eq!(
            empty.flows[0].start, fixture.first,
            "it starts at the first frame"
        );
        assert!(
            empty.interactions.is_empty(),
            "and no layer's own properties"
        );
    }

    #[test]
    fn a_layer_with_no_interaction_shows_the_empty_state_for_its_list() {
        let fixture = fixture();
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        assert_eq!(model.count, Fold::One(0));
        assert!(
            model.interactions.is_empty(),
            "a layer with no interactions has no rows"
        );
        // And the page's flows are still there: the empty state is a
        // different panel, not a panel with no rows.
        assert!(model.flows.is_empty(), "the page has no flows yet");
        assert_eq!(
            model.free_frame,
            Some(fixture.first),
            "so a frame is free to start one"
        );
    }

    #[test]
    fn a_selection_that_disagrees_is_mixed_per_property() {
        let mut fixture = fixture();
        fixture.with_navigation();
        // A second button, with a different trigger.
        let other = created_id(
            &fixture
                .session
                .execute(
                    "node.create",
                    &json!({
                        "type": "rectangle",
                        "parent": fixture.first,
                        "x": 10.0,
                        "y": 50.0,
                        "width": 80.0,
                        "height": 30.0,
                        "name": "Other",
                    }),
                )
                .expect("a rectangle"),
        );
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [other],
                    "trigger": { "type": "onHover" },
                    "action": { "type": "navigate", "dest": fixture.second },
                }),
            )
            .expect("the second button gets an interaction");
        let doc = fixture.doc();

        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button, other]);
        assert_eq!(
            model.count,
            Fold::One(1),
            "both layers hold one interaction, so there is one row"
        );
        assert_eq!(
            model.interactions[0].trigger,
            Fold::Mixed,
            "and they disagree about the trigger: {}",
            model.interactions[0].trigger.word().unwrap_or("")
        );
        assert_eq!(
            model.interactions[0].summary,
            Fold::One("Navigate to Second".to_owned()),
            "but they agree about what it does, so that row is not mixed"
        );
        assert_eq!(model.interactions[0].trigger.word().unwrap_or(""), MIXED);
    }

    #[test]
    fn a_selection_with_a_different_number_of_interactions_is_mixed() {
        let mut fixture = fixture();
        fixture.with_navigation();
        let doc = fixture.doc();
        // The frame holds none, the button holds one: there is no one list.
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.first, fixture.button]);
        assert!(
            model.count.is_mixed(),
            "two layers with a different number of interactions have no one list"
        );
        assert!(model.interactions.is_empty(), "and so no rows are shown");
    }

    // ── The commands ─────────────────────────────────────────────────────────

    #[test]
    fn a_change_carries_the_engines_exact_command_id_and_params() {
        let (command, params) = ProtoAction::AddInteraction {
            ids: vec![NodeId(7)],
            trigger: Trigger::OnClick,
            action: Action::Navigate {
                dest: NodeId(9),
                preserve_scroll: false,
            },
        }
        .command();
        assert_eq!(command, "proto.interaction.add");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["trigger"], json!({ "type": "onClick" }));
        assert_eq!(params["action"], json!({ "type": "navigate", "dest": 9 }));

        let (command, params) = ProtoAction::AddFlow { start: NodeId(3) }.command();
        assert_eq!(command, "proto.flow.add");
        assert_eq!(params["start"], json!(3));

        let (command, params) = ProtoAction::RenameFlow {
            start: NodeId(3),
            name: Some("Checkout".to_owned()),
            description: None,
        }
        .command();
        assert_eq!(command, "proto.flow.rename");
        assert_eq!(params["start"], json!(3));
        assert_eq!(params["name"], json!("Checkout"));
        assert!(
            params.get("description").is_none(),
            "a rename that does not change the description does not send one"
        );

        let (command, params) = ProtoAction::RemoveFlow { start: NodeId(3) }.command();
        assert_eq!(command, "proto.flow.remove");
        assert_eq!(params["start"], json!(3));

        let (command, params) = ProtoAction::RemoveInteraction {
            ids: vec![NodeId(7)],
            index: 2,
        }
        .command();
        assert_eq!(command, "proto.interaction.remove");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["index"], json!(2));

        let (command, params) = ProtoAction::ClearInteractions {
            ids: vec![NodeId(7)],
        }
        .command();
        assert_eq!(command, "proto.interaction.clear");
        assert_eq!(params["ids"], json!([7]));
    }

    #[test]
    fn replacing_the_interactions_is_one_command_and_one_undo_step() {
        let (command, params) = ProtoAction::ReplaceInteractions {
            ids: vec![NodeId(7)],
            trigger: Trigger::OnClick,
            action: Action::Back,
        }
        .command();
        assert_eq!(command, "command.batch");
        assert_eq!(params["label"], json!("Replace interactions"));
        let steps = params["commands"].as_array().expect("the steps");
        assert_eq!(steps.len(), 2, "the old ones go, and one new one comes");
        assert_eq!(steps[0]["command"], json!("proto.interaction.clear"));
        assert_eq!(steps[0]["params"]["ids"], json!([7]));
        assert_eq!(steps[1]["command"], json!("proto.interaction.add"));
        assert_eq!(steps[1]["params"]["ids"], json!([7]));
        assert_eq!(steps[1]["params"]["trigger"], json!({ "type": "onClick" }));
        assert_eq!(steps[1]["params"]["action"], json!({ "type": "back" }));
    }

    #[test]
    fn a_change_to_an_interaction_uses_the_engines_own_field_names() {
        let (command, params) = ProtoAction::PatchInteraction {
            ids: vec![NodeId(7)],
            index: 0,
            patch: json!({ "transition": { "type": "moveIn", "direction": "top" } }),
        }
        .command();
        assert_eq!(command, "proto.interaction.set");
        assert_eq!(params["index"], json!(0));
        assert_eq!(
            params["transition"],
            json!({ "type": "moveIn", "direction": "top" }),
            "the transition is the engine's own, with its own field names"
        );
    }

    #[test]
    fn the_scroll_change_is_a_node_set_with_the_engines_own_spelling() {
        let (command, params) = ProtoAction::Scroll {
            ids: vec![NodeId(7)],
            prop: ScrollProp::Position,
            value: ScrollSetting::Position(ScrollPosition::Fixed),
        }
        .command();
        assert_eq!(command, "node.set");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["props"]["scrollPosition"], json!("fixed"));

        let (command, params) = ProtoAction::Scroll {
            ids: vec![NodeId(7)],
            prop: ScrollProp::Overflow,
            value: ScrollSetting::Overflow(Overflow::Vertical),
        }
        .command();
        assert_eq!(command, "node.set");
        assert_eq!(params["props"]["overflow"], json!("vertical"));
    }

    #[test]
    fn the_settings_change_names_only_what_it_changes() {
        let (command, params) = ProtoAction::Settings {
            edit: SettingsEdit {
                device: Some("iPhone 16".to_owned()),
                ..SettingsEdit::default()
            },
        }
        .command();
        assert_eq!(command, "proto.settings");
        assert_eq!(params["device"], json!("iPhone 16"));
        assert_eq!(
            params.as_object().map(|object| object.len()),
            Some(1),
            "only the device is sent, so the rest of the settings are left alone"
        );
    }

    #[test]
    fn the_device_controls_turn_and_swap_the_custom_screen() {
        let (command, params) = ProtoAction::Settings {
            edit: SettingsEdit {
                rotation: Some(DeviceRotation::Landscape),
                ..SettingsEdit::default()
            },
        }
        .command();
        assert_eq!(command, "proto.settings");
        assert_eq!(params["rotation"], json!("landscape"));

        let (command, params) = ProtoAction::Settings {
            edit: SettingsEdit {
                width: Some(720.0),
                height: Some(1280.0),
                ..SettingsEdit::default()
            },
        }
        .command();
        assert_eq!(command, "proto.settings");
        assert_eq!(params["width"], json!(720.0));
        assert_eq!(params["height"], json!(1280.0));
    }

    #[test]
    fn a_typed_custom_side_is_clamped_and_rounded() {
        for (field, key, typed, expected) in [
            (ProtoField::DeviceWidth, "width", "640.4", 640.0),
            (ProtoField::DeviceHeight, "height", "20000", 10_000.0),
        ] {
            let mut state = ProtoPanelState::new();
            state.draft = Some(ProtoDraft {
                variable: None,
                field,
                text: typed.to_owned(),
                select_all: true,
                ids: Vec::new(),
                index: None,
                trigger: None,
                path: Vec::new(),
            });
            let (command, params) = state
                .handle_key("enter", gpui::Modifiers::none())
                .expect("Enter commits the side")
                .command();
            assert_eq!(command, "proto.settings");
            assert_eq!(params[key], json!(expected), "{typed} becomes {expected}");
            assert_eq!(
                params.as_object().map(|object| object.len()),
                Some(1),
                "only the side that was typed is sent"
            );
        }
    }

    #[test]
    fn a_scroll_offset_keeps_the_destination_and_the_other_axis() {
        let mut state = ProtoPanelState::new();
        state.draft = Some(ProtoDraft {
            variable: None,
            field: ProtoField::ScrollOffset {
                index: 0,
                action: 0,
                dest: NodeId(9),
                offset: [10.0, 60.0],
                axis: 0,
            },
            text: "25".to_owned(),
            select_all: true,
            ids: vec![NodeId(7)],
            index: Some(0),
            trigger: None,
            path: Vec::new(),
        });
        let (command, params) = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("Enter commits the offset")
            .command();
        assert_eq!(command, "proto.action.set");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["index"], json!(0));
        assert_eq!(params["path"], json!([0]));
        assert_eq!(
            params["action"],
            json!({ "type": "scrollTo", "dest": 9, "offset": [25.0, 60.0] }),
            "the action is replaced whole, so the destination and Y survive an X edit"
        );
    }

    #[test]
    fn a_field_edit_on_the_second_action_addresses_it_and_leaves_the_first_alone() {
        let mut fixture = fixture();
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "actions": [
                        { "type": "navigate", "dest": fixture.second },
                        { "type": "openUrl", "url": "https://example.com", "newTab": true },
                    ],
                }),
            )
            .expect("the button gets two actions");
        // The second action's link field, edited the way the panel opens it.
        let mut state = ProtoPanelState::new();
        state.draft = Some(ProtoDraft {
            variable: None,
            field: ProtoField::Url {
                index: 0,
                action: 1,
                new_tab: false,
            },
            text: "https://spool.example".to_owned(),
            select_all: true,
            ids: vec![fixture.button],
            index: Some(0),
            trigger: None,
            path: Vec::new(),
        });
        let (command, params) = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("Enter commits the link")
            .command();
        assert_eq!(command, "proto.action.set");
        assert_eq!(params["index"], json!(0), "the interaction's index");
        assert_eq!(
            params["path"],
            json!([1]),
            "the second action is addressed by its path"
        );
        assert_eq!(
            params["action"],
            json!({ "type": "openUrl", "url": "https://spool.example", "new_tab": false })
        );

        // The engine takes it, and the first action is left alone.
        fixture
            .session
            .execute(&command, &params)
            .expect("the engine takes the command");
        let doc = fixture.doc();
        let actions = doc.node(fixture.button).expect("the button").interactions[0]
            .actions
            .clone();
        assert_eq!(actions.len(), 2);
        assert_eq!(
            actions[0],
            Action::Navigate {
                dest: fixture.second,
                preserve_scroll: false,
            },
            "the first action is untouched"
        );
        assert_eq!(
            actions[1],
            Action::OpenUrl {
                url: "https://spool.example".to_owned(),
                new_tab: false,
            }
        );
    }

    #[test]
    fn a_nested_action_is_committed_by_its_whole_path() {
        let mut state = ProtoPanelState::new();
        state.draft = Some(ProtoDraft {
            variable: None,
            field: ProtoField::Url {
                index: 0,
                action: 0,
                new_tab: false,
            },
            text: "https://spool.example".to_owned(),
            select_all: true,
            ids: vec![NodeId(7)],
            index: Some(0),
            trigger: None,
            path: vec![1, 0, 2],
        });
        let (command, params) = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("Enter commits the link")
            .command();
        assert_eq!(command, "proto.action.set");
        assert_eq!(
            params["path"],
            json!([1, 0, 2]),
            "an action in a block is addressed by the whole way in, not by its index in the block"
        );
    }

    /// Two actions at the same local index in different blocks are two menus.
    ///
    /// A menu used to be keyed by the local index alone, so opening action 0 of
    /// one block opened action 0 of every block, and both rows answered one
    /// debug selector. The path is what tells them apart.
    #[test]
    fn two_actions_at_the_same_local_index_in_different_blocks_have_different_menu_keys() {
        let first = ProtoMenu::ActionKind(ActionAt {
            index: 0,
            path: vec![0, 0, 0],
        });
        let second = ProtoMenu::ActionKind(ActionAt {
            index: 0,
            path: vec![0, 1, 0],
        });
        assert_ne!(first, second, "the block is part of the menu's key");
        assert_ne!(
            path_slug(&[0, 0, 0]),
            path_slug(&[0, 1, 0]),
            "and of the debug selector its row answers"
        );
        // A top-level action's path is one index, so its selector is the one
        // it had when the menu named only the local index.
        assert_eq!(path_slug(&[2]), "2");
        // The menu clones rather than copies now, and a clone is the same menu.
        assert_eq!(first.clone(), first);
    }

    #[test]
    fn a_conditional_block_is_added_edited_and_removed() {
        let ids = vec![NodeId(7)];
        let (command, params) = ProtoAction::AddBlock {
            ids: ids.clone(),
            index: 0,
            path: vec![1],
            else_block: false,
        }
        .command();
        assert_eq!(command, "proto.conditional.addBlock");
        assert_eq!(params["path"], json!([1]));
        assert!(params.get("else").is_none(), "an else if by default");
        let (_, params) = ProtoAction::AddBlock {
            ids: ids.clone(),
            index: 0,
            path: vec![1],
            else_block: true,
        }
        .command();
        assert_eq!(params["else"], json!(true), "the else block asks for it");
        let (command, params) = ProtoAction::RemoveBlock {
            ids: ids.clone(),
            index: 0,
            path: vec![1],
            block: 2,
        }
        .command();
        assert_eq!(command, "proto.conditional.removeBlock");
        assert_eq!(params["block"], json!(2));
        // The condition field sends the text the block was typed with.
        let mut state = ProtoPanelState::new();
        state.draft = Some(ProtoDraft {
            variable: None,
            field: ProtoField::Condition {
                index: 0,
                action: 1,
                block: 0,
            },
            text: "count >= 3".to_owned(),
            select_all: true,
            ids,
            index: Some(0),
            trigger: None,
            path: Vec::new(),
        });
        let (command, params) = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("Enter commits the condition")
            .command();
        assert_eq!(command, "proto.conditional.setCondition");
        assert_eq!(params["path"], json!([1]));
        assert_eq!(params["expression"], json!("count >= 3"));
    }

    #[test]
    fn an_overlay_background_edits_its_hex_and_alpha() {
        let draft = |text: &str, alpha: bool| ProtoDraft {
            variable: None,
            field: ProtoField::OverlayBackground {
                index: 0,
                action: 0,
                dest: NodeId(9),
                position: OverlayPosition::TopLeft,
                close_on_outside: true,
                anchor: OverlayAnchor::Screen,
                offset: None,
                background: figcraft_doc::color::Color::new(0.1, 0.2, 0.3, 0.5),
                alpha,
            },
            text: text.to_owned(),
            select_all: true,
            ids: vec![NodeId(7)],
            index: Some(0),
            trigger: None,
            path: Vec::new(),
        };
        let mut state = ProtoPanelState::new();
        let read = |state: &mut ProtoPanelState, draft| {
            state.draft = Some(draft);
            let (command, params) = state
                .handle_key("enter", gpui::Modifiers::none())
                .expect("Enter commits the background")
                .command();
            assert_eq!(command, "proto.action.set");
            serde_json::from_value::<figcraft_doc::color::Color>(
                params["action"]["background"].clone(),
            )
            .expect("a colour")
        };
        let color = read(&mut state, draft("#ff0000", false));
        assert!((color.r - 1.0).abs() < 1e-6, "the hex is read");
        assert!((color.a - 0.5).abs() < 1e-6, "six digits keep the alpha");
        let color = read(&mut state, draft("50", true));
        assert!(
            (color.a - 0.5).abs() < 1e-6,
            "the alpha field is a percentage"
        );
    }

    #[test]
    fn an_overlay_offset_keeps_the_other_axis_and_the_rest() {
        let mut state = ProtoPanelState::new();
        state.draft = Some(ProtoDraft {
            variable: None,
            field: ProtoField::OverlayOffset {
                index: 0,
                action: 0,
                dest: NodeId(9),
                position: OverlayPosition::BottomRight,
                close_on_outside: false,
                background: None,
                anchor: OverlayAnchor::TriggerOutside,
                offset: [10.0, 60.0],
                axis: 0,
            },
            text: "25".to_owned(),
            select_all: true,
            ids: vec![NodeId(7)],
            index: Some(0),
            trigger: None,
            path: Vec::new(),
        });
        let (command, params) = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("Enter commits the offset")
            .command();
        assert_eq!(command, "proto.action.set");
        assert_eq!(params["path"], json!([0]));
        assert_eq!(params["action"]["dest"], json!(9));
        assert_eq!(
            params["action"]["offset"],
            json!([25.0, 60.0]),
            "X changed, Y kept"
        );
    }

    #[test]
    fn an_anchor_change_keeps_the_rest_of_the_overlay() {
        let action = Action::OpenOverlay {
            dest: NodeId(9),
            position: OverlayPosition::BottomRight,
            close_on_outside: false,
            background: None,
            offset: Some([10.0, 60.0]),
            anchor: OverlayAnchor::Screen,
        };
        let next = with_overlay_anchor(&action, OverlayAnchor::TriggerOutside);
        assert_eq!(
            next,
            Action::OpenOverlay {
                dest: NodeId(9),
                position: OverlayPosition::BottomRight,
                close_on_outside: false,
                background: None,
                offset: Some([10.0, 60.0]),
                anchor: OverlayAnchor::TriggerOutside,
            }
        );
    }

    #[test]
    fn a_new_action_is_added_at_the_end() {
        let (command, params) = ProtoAction::AddAction {
            ids: vec![NodeId(7)],
            index: 0,
            path: vec![0],
            action: Action::Back,
        }
        .command();
        assert_eq!(command, "proto.action.add");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["index"], json!(0));
        assert_eq!(params["action"], json!({ "type": "back" }));
        assert_eq!(params["path"], json!([0]), "the end of the top-level list");
        // A conditional block's path is the whole way in.
        let (_, params) = ProtoAction::AddAction {
            ids: vec![NodeId(7)],
            index: 0,
            path: vec![1, 0, 2],
            action: Action::Back,
        }
        .command();
        assert_eq!(params["path"], json!([1, 0, 2]));
    }

    #[test]
    fn an_action_moves_and_is_removed_by_path() {
        let ids = vec![NodeId(7)];
        let (command, params) = ProtoAction::MoveAction {
            ids: ids.clone(),
            index: 0,
            path: vec![2],
            to: 1,
        }
        .command();
        assert_eq!(command, "proto.action.move");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["index"], json!(0));
        assert_eq!(params["path"], json!([2]));
        assert_eq!(params["to"], json!(1));
        let (command, params) = ProtoAction::RemoveAction {
            ids,
            index: 0,
            path: vec![2],
        }
        .command();
        assert_eq!(command, "proto.action.remove");
        assert_eq!(params["path"], json!([2]));
    }

    #[test]
    fn a_new_interaction_goes_to_the_next_frame() {
        let fixture = fixture();
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        match model.default_action() {
            Action::Navigate { dest, .. } => assert_eq!(
                dest, fixture.second,
                "the button navigates to the other frame, not to its own"
            ),
            other => panic!("a click should navigate: {other:?}"),
        }
    }

    // ── The prototype mode: the connections on the canvas ───────────────────

    #[test]
    fn the_connections_are_the_layers_that_act_on_another_frame() {
        let mut fixture = fixture();
        fixture.with_navigation();
        let doc = fixture.doc();
        let view = ViewState::default();
        let viewport = Viewport::empty();

        let connections = proto_connections(&doc, fixture.page, &view, viewport);
        assert_eq!(
            connections.len(),
            1,
            "the button has one interaction, and it points at the second frame"
        );
        assert_eq!(connections[0].source, fixture.button);
        assert_eq!(connections[0].index, 0);
        assert_eq!(connections[0].dest, fixture.second);
        // The curve leaves the source on the side facing the destination, and
        // ends at the destination's facing side.
        assert!(
            connections[0].points[0].x < connections[0].points[3].x,
            "the second frame is to the right, so the curve leaves on the right: {:?}",
            connections[0].points
        );
    }

    #[test]
    fn a_pointer_over_a_connection_finds_it() {
        let mut fixture = fixture();
        fixture.with_navigation();
        let doc = fixture.doc();
        let view = ViewState::default();
        let viewport = Viewport::empty();
        let connections = proto_connections(&doc, fixture.page, &view, viewport);
        // A point on the curve, not one of its control points: only the curve
        // itself is what a pointer can be over.
        let middle = bezier(&connections[0].points, 0.5);
        assert_eq!(
            connection_at(&connections, middle),
            Some((fixture.button, 0)),
            "a pointer over the curve finds the connection"
        );
        assert_eq!(
            connection_at(
                &connections,
                GPoint {
                    x: -100.0,
                    y: -100.0
                }
            ),
            None,
            "and a pointer far away finds nothing"
        );
    }

    // ── The panel, in a real window ─────────────────────────────────────────

    /// A surface that holds the panel and remembers what it asked for.
    struct TestHost {
        model: ProtoModel,
        state: Rc<RefCell<ProtoPanelState>>,
        actions: Vec<ProtoAction>,
    }

    impl TestHost {
        fn new(model: ProtoModel) -> Self {
            Self {
                model,
                state: Rc::new(RefCell::new(ProtoPanelState::new())),
                actions: Vec::new(),
            }
        }
    }

    impl ProtoHost for TestHost {
        fn run_proto_action(&mut self, action: ProtoAction, _cx: &mut Context<Self>) {
            self.actions.push(action);
        }
    }

    impl Render for TestHost {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            proto_panel(&self.model, &self.state, cx)
        }
    }

    /// The panel, on its own, in a real window.
    ///
    /// The panel is renderable on its own, so it can be put in a window of its
    /// own: a test that puts it in the Inspector would be measuring the
    /// Inspector's layout as much as the panel's.
    #[gpui::test]
    fn the_prototyping_panel_lays_out_in_a_real_window(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture.with_navigation().with_flow();
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);

        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();

        let panel = window
            .debug_bounds("proto-panel")
            .expect("the panel is laid out");
        assert!(
            panel.size.height > px(0.0),
            "the panel has no height, so nothing can be drawn in it: {panel:?}"
        );
        assert!(
            panel.size.width > px(0.0),
            "the panel has no width: {panel:?}"
        );

        // The layer's interaction is one of the rows the panel draws.
        let row = window
            .debug_bounds("proto-interaction-0")
            .expect("the interaction is drawn as a row");
        assert!(
            row.size.height > px(0.0),
            "the row is drawn with no height: {row:?}"
        );
        assert!(
            row.origin.y >= panel.origin.y && row.bottom() <= panel.bottom(),
            "the row is drawn inside the panel: row {row:?} panel {panel:?}"
        );
    }

    #[gpui::test]
    fn adding_an_interaction_opens_its_editor(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();

        let add = window
            .debug_bounds("proto-interaction-add")
            .expect("the add button is drawn");
        window.simulate_click(add.center(), gpui::Modifiers::none());
        window.run_until_parked();

        let (command, params) = window.update(|_, cx| {
            host.read_with(cx, |host, _| {
                assert_eq!(
                    host.state.borrow().editing,
                    Some((fixture.button, 0)),
                    "the new interaction's editor opens"
                );
                host.actions.last().expect("the add was run").command()
            })
        });
        assert_eq!(command, "proto.interaction.add");

        // The host only records the change; the engine is what makes it, so
        // run it here and show the panel the document it makes.
        fixture
            .session
            .execute(&command, &params)
            .expect("the engine adds the interaction");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        window.update(|_, cx| {
            host.update(cx, |host, _cx| host.model = model);
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("proto-interaction-editor-0").is_some(),
            "the editor is drawn under the interaction it made"
        );
    }

    #[gpui::test]
    fn the_interaction_editors_easing_curve_draws(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture.with_navigation().with_dissolve().with_flow();
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, app| {
            host.update(app, |host, _| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let curve = window
            .debug_bounds("proto-interaction-curve-0")
            .expect("the easing curve draws in the interaction editor");
        assert!(
            curve.size.height > px(0.0),
            "the curve has no height: {curve:?}"
        );
    }

    #[gpui::test]
    fn an_instant_transition_hides_the_timing_rows(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture.with_navigation();
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        // A new interaction's transition is Instant: nothing is shown in
        // between, so there is no easing to pick, no duration to set and no
        // curve to preview.
        for selector in [
            "proto-interaction-easing-0",
            "proto-interaction-duration-0",
            "proto-interaction-curve-0",
        ] {
            assert!(
                window.debug_bounds(selector).is_none(),
                "{selector} is hidden for an instant transition"
            );
        }

        // A transition that animates shows them.
        fixture.with_dissolve();
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.model = model;
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        for selector in [
            "proto-interaction-easing-0",
            "proto-interaction-duration-0",
            "proto-interaction-curve-0",
        ] {
            assert!(
                window.debug_bounds(selector).is_some(),
                "{selector} is shown for a transition that animates"
            );
        }
    }

    #[gpui::test]
    fn a_spring_shows_its_settling_time_instead_of_the_duration_field(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "action": { "type": "back" },
                    "transition": { "type": "dissolve" },
                    "easing": "gentle",
                }),
            )
            .expect("a spring interaction");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window
                .debug_bounds("proto-interaction-spring-duration-0")
                .is_some(),
            "a spring shows how long it settles for"
        );
        assert!(
            window
                .debug_bounds("proto-interaction-duration-0")
                .is_none(),
            "and its duration is not a field: it follows from the spring"
        );

        // A curve's duration is the field again.
        fixture
            .session
            .execute(
                "proto.interaction.set",
                &json!({ "ids": [fixture.button], "index": 0, "easing": "linear" }),
            )
            .expect("a curve");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.model = model;
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window
                .debug_bounds("proto-interaction-duration-0")
                .is_some(),
            "a curve's duration is set by its field"
        );
        assert!(
            window
                .debug_bounds("proto-interaction-spring-duration-0")
                .is_none(),
            "and it has no settling time to show"
        );
    }

    #[gpui::test]
    fn the_curve_preview_starts_when_the_easing_opens_or_changes(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture.with_navigation().with_dissolve();
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert_eq!(
            window.update(|_, cx| host.read_with(cx, |host, _| host.state.borrow().curve)),
            None,
            "the curve is not playing before its control opens"
        );

        let control = window
            .debug_bounds("proto-interaction-easing-0")
            .expect("the easing control is drawn");
        window.simulate_click(control.center(), gpui::Modifiers::none());
        window.run_until_parked();
        assert!(
            window
                .update(|_, cx| host.read_with(cx, |host, _| host.state.borrow().curve))
                .is_some_and(|(index, _)| index == 0),
            "opening the easing control starts its curve"
        );

        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        // The play has ended: choosing an easing starts it over.
        window.update(|_, cx| {
            host.update(cx, |host, _cx| host.state.borrow_mut().curve = None);
        });
        let option = window
            .debug_bounds("proto-interaction-easing-option-0-Ease in")
            .expect("the easings are offered");
        window.simulate_click(option.center(), gpui::Modifiers::none());
        window.run_until_parked();
        assert!(
            window
                .update(|_, cx| host.read_with(cx, |host, _| host.state.borrow().curve))
                .is_some_and(|(index, _)| index == 0),
            "choosing an easing starts its curve"
        );
    }

    #[gpui::test]
    fn the_editor_is_about_one_layer_and_closes_when_the_selection_moves(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture.with_navigation();
        // A second layer with an interaction of its own.
        let other = created_id(
            &fixture
                .session
                .execute(
                    "node.create",
                    &json!({
                        "type": "rectangle",
                        "parent": fixture.first,
                        "x": 10.0,
                        "y": 50.0,
                        "width": 80.0,
                        "height": 30.0,
                        "name": "Other",
                    }),
                )
                .expect("a rectangle"),
        );
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [other],
                    "trigger": { "type": "onClick" },
                    "action": { "type": "navigate", "dest": fixture.second },
                }),
            )
            .expect("the second layer gets an interaction");
        let doc = fixture.doc();

        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        // The editor is open for the button.
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("proto-interaction-editor-0").is_some(),
            "the editor is drawn for the layer it is about"
        );

        // The selection moves to the other layer: the editor is about the
        // first one, so it closes rather than showing the other layer's
        // interaction of the same index.
        let moved = ProtoModel::read(&doc, fixture.page, &[other]);
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.model = moved;
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("proto-interaction-editor-0").is_none(),
            "the editor closed when the selection moved to another layer"
        );
    }

    #[gpui::test]
    fn the_prototyping_panel_shows_the_empty_state_when_nothing_is_selected(
        cx: &mut TestAppContext,
    ) {
        let mut fixture = fixture();
        fixture.with_flow();
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[]);

        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();

        let panel = window
            .debug_bounds("proto-panel")
            .expect("the panel is laid out");
        assert!(panel.size.height > px(0.0), "the panel has no height");
        // The page's flow is listed, and the prototype's settings are there.
        assert!(
            window
                .debug_bounds(selector(format!("proto-flow-name-{}", fixture.first)))
                .is_some(),
            "the page's flow is drawn"
        );
        assert!(
            window.debug_bounds("proto-device").is_some(),
            "the prototype's settings are drawn"
        );
        // And no layer's interactions, because no layer is selected.
        assert!(
            window.debug_bounds("proto-interaction-0").is_none(),
            "the empty state has no interaction rows"
        );
    }

    #[gpui::test]
    fn the_easing_menu_offers_a_custom_easing(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "action": { "type": "back" },
                }),
            )
            .expect("an interaction");
        fixture.with_dissolve();
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(1200.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let control = window
            .debug_bounds("proto-interaction-easing-0")
            .expect("the easing control is drawn");
        window.simulate_click(control.center(), gpui::Modifiers::none());
        window.run_until_parked();
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(1200.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let option = window
            .debug_bounds("proto-interaction-easing-option-0-Custom bezier")
            .expect("the custom bezier is offered");
        window.simulate_click(option.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let actions = window.update(|_, cx| host.read_with(cx, |host, _| host.actions.clone()));
        assert!(
            matches!(
                actions.last(),
                Some(ProtoAction::PatchInteraction { patch, .. })
                    if serde_json::from_value::<Easing>(patch["easing"].clone()).ok()
                        == Some(Easing::CUSTOM_BEZIER)
            ),
            "the custom bezier is asked for: {actions:?}"
        );
    }

    #[gpui::test]
    fn a_key_trigger_flips_between_press_and_release(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "keyPress", "key": "a" },
                    "action": { "type": "back" },
                }),
            )
            .expect("an interaction");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window
                .debug_bounds("proto-interaction-key-hold-0")
                .is_some(),
            "the hold field is drawn beside the key"
        );
        let phase = window
            .debug_bounds("proto-interaction-key-phase-0")
            .expect("the phase button is drawn");
        window.simulate_click(phase.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let actions = window.update(|_, cx| host.read_with(cx, |host, _| host.actions.clone()));
        assert!(
            matches!(
                actions.last(),
                Some(ProtoAction::PatchInteraction { patch, .. })
                    if patch["trigger"]["type"] == json!("keyRelease")
                        && patch["trigger"]["key"] == json!("a")
            ),
            "the release is asked for: {actions:?}"
        );
    }

    #[gpui::test]
    fn a_set_variable_picks_its_variable(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        let collection = fixture
            .session
            .execute("variable.createCollection", &json!({ "name": "Theme" }))
            .expect("a collection")["id"]
            .as_str()
            .expect("an id")
            .to_owned();
        let make = |session: &mut figcraft_engine::Session, name: &str| {
            session
                .execute(
                    "variable.create",
                    &json!({
                        "collection": collection,
                        "name": name,
                        "type": "color",
                        "value": "#2266cc",
                    }),
                )
                .expect("a variable")["id"]
                .as_str()
                .expect("an id")
                .to_owned()
        };
        let first = make(&mut fixture.session, "brand");
        let second = make(&mut fixture.session, "accent");
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "action": { "type": "setVariable", "variable": first, "value": "#2266cc" },
                }),
            )
            .expect("an interaction");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let control = window
            .debug_bounds("proto-set-variable-variable-0-0")
            .expect("the variable control is drawn");
        window.simulate_click(control.center(), gpui::Modifiers::none());
        window.run_until_parked();
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let option = window
            .debug_bounds("proto-set-variable-variable-0-0-option-accent")
            .expect("the other variable is offered");
        window.simulate_click(option.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let actions = window.update(|_, cx| host.read_with(cx, |host, _| host.actions.clone()));
        assert!(
            matches!(
                actions.last(),
                Some(ProtoAction::SetAction { action: Action::SetVariable { variable, .. }, path, .. }) if variable == &second && path == &vec![0]
            ),
            "the variable is asked for: {actions:?}"
        );
        // The value beside it: its commit is the unit test below.
        assert!(
            window
                .debug_bounds("proto-set-variable-value-0-0")
                .is_some(),
            "the value field is drawn"
        );
    }

    #[test]
    fn a_custom_easing_number_edits_its_part() {
        let mut state = ProtoPanelState::new();
        state.draft = Some(ProtoDraft {
            variable: None,
            field: ProtoField::EasingNumber {
                index: 0,
                easing: Easing::CustomBezier {
                    x1: 0.1,
                    y1: 0.2,
                    x2: 0.3,
                    y2: 0.4,
                },
                part: 2,
            },
            text: "0.9".to_owned(),
            select_all: true,
            ids: vec![NodeId(7)],
            index: Some(0),
            trigger: None,
            path: Vec::new(),
        });
        let (command, params) = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("Enter commits the number")
            .command();
        assert_eq!(command, "proto.interaction.set");
        let back: Easing =
            serde_json::from_value(params["easing"].clone()).expect("an easing comes back");
        assert_eq!(
            back,
            Easing::CustomBezier {
                x1: 0.1,
                y1: 0.2,
                x2: 0.9,
                y2: 0.4
            },
            "the third number changed and the others stayed"
        );
    }

    #[test]
    fn a_springs_duration_is_its_settling_time_not_the_field() {
        // A curve's duration is the one that was set.
        assert_eq!(duration_text(Easing::Linear, 300), "300 ms");
        // A spring plays until it settles: what the duration field says does
        // not change how long it takes.
        assert!(Easing::Gentle.is_spring());
        assert_eq!(
            duration_text(Easing::Gentle, 100),
            duration_text(Easing::Gentle, 5_000),
            "a spring ignores the duration that was set"
        );
        assert_ne!(
            duration_text(Easing::Gentle, 300),
            duration_text(Easing::Quick, 300),
            "different springs settle at different times"
        );
    }

    #[test]
    fn a_key_spec_is_the_engines_spelling_of_the_key_and_its_modifiers() {
        let none = gpui::Modifiers::none();
        assert_eq!(key_spec("a", none), "A", "a plain key names itself");
        assert_eq!(
            key_spec(
                "a",
                gpui::Modifiers {
                    shift: true,
                    ..none
                }
            ),
            "Shift+A"
        );
        // `KeyMods::combo` writes the modifiers in the engine's order:
        // Ctrl, Alt, Shift, Cmd.
        assert_eq!(
            key_spec(
                "a",
                gpui::Modifiers {
                    shift: true,
                    platform: true,
                    ..none
                }
            ),
            "Shift+Cmd+A",
            "the platform key is the engine's Cmd"
        );
        assert_eq!(
            key_spec("enter", none),
            "Enter",
            "a named key keeps its name"
        );
        assert_eq!(
            key_spec("left", none),
            "ArrowLeft",
            "GPUI's name is normalized to the engine's"
        );
    }

    #[test]
    fn the_controller_menu_names_every_button_as_the_reference_does() {
        assert_eq!(
            GAMEPAD_BUTTON_NAMES.len(),
            GAMEPAD_BUTTONS.len(),
            "every button the menu offers has a row of names"
        );
        let reference = figcraft_doc::proto::GAMEPAD_NAMES;
        assert_eq!(
            reference.len(),
            GAMEPAD_BUTTONS.len(),
            "the reference names every button too"
        );
        for (index, (button, (xbox, playstation, switch))) in GAMEPAD_BUTTONS
            .into_iter()
            .zip(GAMEPAD_BUTTON_NAMES)
            .enumerate()
        {
            // The engine names a button by its place on a standard controller,
            // which is Xbox's word for it ("Gamepad A").
            assert_eq!(
                button.strip_prefix("Gamepad "),
                Some(xbox),
                "{button} is Xbox's {xbox}"
            );
            assert_eq!(
                (playstation, switch),
                reference[index],
                "{button} is the button the reference calls {playstation} · {switch}"
            );
        }
    }

    #[test]
    fn a_key_capture_takes_the_next_key_with_its_modifiers() {
        let draft = |trigger: Trigger| ProtoDraft {
            variable: None,
            field: ProtoField::Key(0),
            text: String::new(),
            select_all: true,
            ids: vec![NodeId(7)],
            index: Some(0),
            trigger: Some(trigger),
            path: Vec::new(),
        };
        let mut state = ProtoPanelState::new();
        state.draft = Some(draft(Trigger::KeyPress { key: String::new() }));
        assert!(state.capturing_key(), "the key field is a capture");
        let action = state
            .handle_key(
                "a",
                gpui::Modifiers {
                    shift: true,
                    ..gpui::Modifiers::none()
                },
            )
            .expect("the captured key is a change");
        let patch = match action {
            ProtoAction::PatchInteraction { patch, .. } => patch,
            other => panic!("a key capture patches the trigger: {other:?}"),
        };
        assert_eq!(
            patch["trigger"],
            json!({ "type": "keyPress", "key": "Shift+A" })
        );
        assert!(state.draft.is_none(), "the capture closes on commit");
        assert!(!state.capturing_key());

        // A chord is one key too: the platform modifier is the engine's Cmd.
        state.draft = Some(draft(Trigger::KeyPress { key: String::new() }));
        let action = state
            .handle_key(
                "a",
                gpui::Modifiers {
                    platform: true,
                    ..gpui::Modifiers::none()
                },
            )
            .expect("the chord is a change");
        let patch = match action {
            ProtoAction::PatchInteraction { patch, .. } => patch,
            other => panic!("a key capture patches the trigger: {other:?}"),
        };
        assert_eq!(
            patch["trigger"],
            json!({ "type": "keyPress", "key": "Cmd+A" })
        );

        // A release trigger stays a release.
        state.draft = Some(draft(Trigger::KeyRelease { key: String::new() }));
        let action = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("the named key is a change");
        let patch = match action {
            ProtoAction::PatchInteraction { patch, .. } => patch,
            other => panic!("a key capture patches the trigger: {other:?}"),
        };
        assert_eq!(
            patch["trigger"],
            json!({ "type": "keyRelease", "key": "Enter" })
        );

        // Escape gives the capture up without a change.
        state.draft = Some(draft(Trigger::KeyPress {
            key: "a".to_owned(),
        }));
        assert_eq!(state.handle_key("escape", gpui::Modifiers::none()), None);
        assert!(state.draft.is_none(), "Escape cancels the capture");
    }

    #[test]
    fn delete_removes_the_open_interaction() {
        let mut state = ProtoPanelState::new();
        state.editing = Some((NodeId(4), 2));
        state.editing_ids = vec![NodeId(4)];
        assert_eq!(
            state.remove_open_interaction(),
            Some(ProtoAction::RemoveInteraction {
                ids: vec![NodeId(4)],
                index: 2
            }),
            "the open interaction is removed from the layers it is on"
        );
        assert!(state.editing.is_none(), "and the editor closes");
        // A field has the keyboard: Delete is a character's.
        let mut state = ProtoPanelState::new();
        state.editing = Some((NodeId(4), 2));
        state.draft = Some(ProtoDraft {
            variable: None,
            field: ProtoField::Key(0),
            text: String::new(),
            select_all: true,
            ids: vec![NodeId(4)],
            index: Some(0),
            trigger: None,
            path: Vec::new(),
        });
        assert!(state.remove_open_interaction().is_none());
    }

    #[test]
    fn an_expression_is_sent_as_the_engines_own_text() {
        // The typed enum cannot spell an expression, so the engine reads its text.
        let mut state = ProtoPanelState::new();
        state.draft = Some(ProtoDraft {
            variable: Some("v1".to_owned()),
            field: ProtoField::SetVariableExpression {
                index: 0,
                action: 2,
            },
            text: "count + 1".to_owned(),
            select_all: true,
            ids: vec![NodeId(7)],
            index: Some(0),
            trigger: None,
            path: Vec::new(),
        });
        let (command, params) = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("Enter commits the expression")
            .command();
        assert_eq!(command, "proto.action.set");
        assert_eq!(params["path"], json!([2]));
        assert_eq!(
            params["action"],
            json!({ "type": "setVariable", "variable": "v1", "expression": "count + 1" })
        );
    }

    #[test]
    fn a_typed_value_is_read_by_its_kind() {
        let mut state = ProtoPanelState::new();
        state.draft = Some(ProtoDraft {
            variable: Some("v1".to_owned()),
            field: ProtoField::SetVariableValue {
                index: 0,
                action: 0,
                kind: figcraft_doc::VariableType::Color,
            },
            text: "red".to_owned(),
            select_all: true,
            ids: vec![NodeId(7)],
            index: Some(0),
            trigger: None,
            path: Vec::new(),
        });
        let (command, params) = state
            .handle_key("enter", gpui::Modifiers::none())
            .expect("Enter commits the value")
            .command();
        assert_eq!(command, "proto.action.set");
        assert_eq!(params["path"], json!([0]));
        assert_eq!(params["action"]["variable"], json!("v1"));
        assert_eq!(
            params["action"]["value"],
            json!(figcraft_doc::color::Color::from_rgb8_const(255, 0, 0).to_css_hex()),
            "a colour name reads as its colour"
        );
        // A text that is not the kind's means nothing: no command.
        state.draft = Some(ProtoDraft {
            variable: Some("v1".to_owned()),
            field: ProtoField::SetVariableValue {
                index: 0,
                action: 0,
                kind: figcraft_doc::VariableType::Number,
            },
            text: "not a number".to_owned(),
            select_all: true,
            ids: vec![NodeId(7)],
            index: Some(0),
            trigger: None,
            path: Vec::new(),
        });
        assert!(state.handle_key("enter", gpui::Modifiers::none()).is_none());
    }

    #[gpui::test]
    fn a_set_variable_mode_picks_its_collection_and_mode(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        let collection = fixture
            .session
            .execute("variable.createCollection", &json!({ "name": "Theme" }))
            .expect("a collection")["id"]
            .as_str()
            .expect("an id")
            .to_owned();
        fixture
            .session
            .execute(
                "variable.addMode",
                &json!({ "collection": collection, "name": "Dark" }),
            )
            .expect("a second mode");
        let doc = fixture.doc();
        let modes: Vec<String> = doc
            .variables
            .collections
            .iter()
            .find(|candidate| candidate.id == collection)
            .map(|candidate| candidate.modes.iter().map(|mode| mode.id.clone()).collect())
            .expect("the collection has modes");
        let mut session = fixture.session;
        session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "action": { "type": "setVariableMode", "collection": collection, "mode": modes[0] },
                }),
            )
            .expect("an interaction");
        let doc = session.doc().expect("a document").clone();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let control = window
            .debug_bounds("proto-set-variable-mode-mode-0-0")
            .expect("the mode control is drawn");
        window.simulate_click(control.center(), gpui::Modifiers::none());
        window.run_until_parked();
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(900.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let option = window
            .debug_bounds(selector(
                "proto-set-variable-mode-mode-0-0-option-Dark".to_owned(),
            ))
            .expect("the second mode is offered");
        window.simulate_click(option.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let actions = window.update(|_, cx| host.read_with(cx, |host, _| host.actions.clone()));
        assert!(
            matches!(
                actions.last(),
                Some(ProtoAction::SetAction { action: Action::SetVariableMode { mode, .. }, path, .. }) if mode == &modes[1] && path == &vec![0]
            ),
            "the mode is asked for: {actions:?}"
        );
    }

    #[gpui::test]
    fn a_conditional_offers_its_blocks(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "action": { "type": "conditional", "blocks": [] },
                }),
            )
            .expect("a conditional interaction");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let add = window
            .debug_bounds("proto-conditional-0-0-add-else")
            .expect("the else block can be added");
        window.simulate_click(add.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let actions = window.update(|_, cx| host.read_with(cx, |host, _| host.actions.clone()));
        assert!(
            matches!(
                actions.last(),
                Some(ProtoAction::AddBlock {
                    else_block: true,
                    ..
                })
            ),
            "the else is asked for: {actions:?}"
        );
    }

    #[gpui::test]
    fn a_nested_action_edit_asks_for_its_whole_path(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "action": {
                        "type": "conditional",
                        "blocks": [{
                            "actions": [
                                { "type": "back" },
                                { "type": "openUrl", "url": "https://spool.example", "newTab": false },
                            ],
                        }],
                    },
                }),
            )
            .expect("a conditional interaction");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(2000.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        // The second action inside the first block is a real editor: its link
        // field is drawn and can be opened.
        let field = window
            .debug_bounds("proto-interaction-url-0-1")
            .expect("the nested action's field is editable");
        window.simulate_click(field.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let action = window
            .update(|_, cx| {
                host.update(cx, |host, _cx| {
                    host.state
                        .borrow_mut()
                        .handle_key("enter", gpui::Modifiers::none())
                })
            })
            .expect("Enter commits the nested link");
        let (_, params) = action.command();
        assert_eq!(
            params["path"],
            json!([0, 0, 1]),
            "the second action of the first block is addressed by the whole path"
        );
    }

    #[gpui::test]
    fn the_overlay_anchor_picks_from_its_menu(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "action": { "type": "openOverlay", "dest": fixture.first },
                }),
            )
            .expect("an interaction");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window
                .debug_bounds("proto-interaction-overlay-offset-x-0-0")
                .is_some(),
            "the manual offset is drawn"
        );
        assert!(
            window
                .debug_bounds("proto-interaction-overlay-background-0-0")
                .is_some(),
            "the background toggle is drawn"
        );
        let control = window
            .debug_bounds("proto-interaction-overlay-anchor-0-0")
            .expect("the anchor control is drawn");
        window.simulate_click(control.center(), gpui::Modifiers::none());
        window.run_until_parked();
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let option = window
            .debug_bounds(selector(format!(
                "proto-interaction-overlay-anchor-option-0-0-{}",
                OVERLAY_ANCHORS[1].1
            )))
            .expect("the anchors are offered");
        window.simulate_click(option.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let actions = window.update(|_, cx| host.read_with(cx, |host, _| host.actions.clone()));
        assert!(
            actions.iter().any(|action| matches!(
                action,
                ProtoAction::SetAction { action: Action::OpenOverlay { anchor: OverlayAnchor::TriggerInside, .. }, path, .. } if path == &vec![0]
            )),
            "the anchor is asked for: {actions:?}"
        );
    }

    #[gpui::test]
    fn the_add_action_button_picks_a_kind(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "action": { "type": "back" },
                }),
            )
            .expect("an interaction");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let add = window
            .debug_bounds("proto-interaction-0-add-action")
            .expect("the list offers a new action");
        window.simulate_click(add.center(), gpui::Modifiers::none());
        window.run_until_parked();
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let option = window
            .debug_bounds(selector(format!(
                "proto-add-action-option-0-{}",
                ACTION_KINDS[0]
            )))
            .expect("the kinds are offered");
        window.simulate_click(option.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let actions = window.update(|_, cx| host.read_with(cx, |host, _| host.actions.clone()));
        assert!(
            matches!(
                actions.last(),
                Some(ProtoAction::AddAction { index: 0, .. })
            ),
            "the add is asked for: {actions:?}"
        );
    }

    #[gpui::test]
    fn an_action_row_moves_and_removes_itself(cx: &mut TestAppContext) {
        // Two actions on one interaction: the first can move down, the second
        // can be taken out - and each asks the engine's own command.
        let mut fixture = fixture();
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "action": { "type": "back" },
                }),
            )
            .expect("an interaction");
        fixture
            .session
            .execute(
                "proto.action.add",
                &json!({ "ids": [fixture.button], "index": 0, "action": { "type": "closeOverlay" } }),
            )
            .expect("a second action");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        let down = window
            .debug_bounds("proto-action-0-0-down")
            .expect("the first action can move down");
        window.simulate_click(down.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let remove = window
            .debug_bounds("proto-action-0-1-remove")
            .expect("the second action can be removed");
        window.simulate_click(remove.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let actions = window.update(|_, cx| host.read_with(cx, |host, _| host.actions.clone()));
        assert!(
            actions.iter().any(|action| matches!(
                action,
                ProtoAction::MoveAction { path, to: 1, .. } if path == &vec![0]
            )),
            "the move is asked for: {actions:?}"
        );
        assert!(
            actions.iter().any(|action| matches!(
                action,
                ProtoAction::RemoveAction { path, .. } if path == &vec![1]
            )),
            "the removal is asked for: {actions:?}"
        );
    }

    #[gpui::test]
    fn the_device_controls_turn_a_phone_and_size_a_custom_screen(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        fixture
            .session
            .execute("proto.settings", &json!({ "device": "iPhone 17" }))
            .expect("the page gets a phone");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("proto-device-rotate").is_some(),
            "a phone turns, so the rotate button is drawn beside the device"
        );

        // A custom screen: its sides are editable, and a button swaps them.
        fixture
            .session
            .execute(
                "proto.settings",
                &json!({ "width": 640.0, "height": 480.0 }),
            )
            .expect("the page gets a custom screen");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[]);
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.model = model;
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("proto-device-width").is_some(),
            "the custom width is editable"
        );
        assert!(
            window.debug_bounds("proto-device-height").is_some(),
            "the custom height is editable"
        );
        assert!(
            window.debug_bounds("proto-device-swap").is_some(),
            "and the sides can be swapped"
        );
        assert!(
            window.debug_bounds("proto-device-rotate").is_none(),
            "a custom screen has no body to turn"
        );
    }

    #[gpui::test]
    fn the_scroll_offset_fields_draw_beside_the_destination(cx: &mut TestAppContext) {
        let mut fixture = fixture();
        let list = created_id(
            &fixture
                .session
                .execute(
                    "node.create",
                    &json!({
                        "type": "rectangle",
                        "parent": fixture.first,
                        "x": 10.0,
                        "y": 50.0,
                        "width": 80.0,
                        "height": 30.0,
                        "name": "List",
                    }),
                )
                .expect("a rectangle"),
        );
        fixture
            .session
            .execute(
                "proto.interaction.add",
                &json!({
                    "ids": [fixture.button],
                    "trigger": { "type": "onClick" },
                    "action": { "type": "scrollTo", "dest": list, "offset": [10.0, 60.0] },
                }),
            )
            .expect("the button scrolls to the list");
        let doc = fixture.doc();
        let model = ProtoModel::read(&doc, fixture.page, &[fixture.button]);
        let (host, window) =
            crate::engine::ui::test_window(cx, |_window, _cx| TestHost::new(model));
        window.update(|_, cx| {
            host.update(cx, |host, _cx| {
                host.state.borrow_mut().editing = Some((fixture.button, 0));
            });
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(720.0)),
            |_, _| host.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window
                .debug_bounds("proto-interaction-scroll-x-0-0")
                .is_some(),
            "the offset's X field is drawn beside the destination"
        );
        assert!(
            window
                .debug_bounds("proto-interaction-scroll-y-0-0")
                .is_some(),
            "and its Y field"
        );
    }
}
