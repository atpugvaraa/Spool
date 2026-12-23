//! The Section panel: section colours, hiding a section's contents, handoff
//! status, resolving a changed status and resizing a frame to fit.
//!
//! Ported from figcraft's Design-panel section controls
//! (`crates/ui-egui/src/panels/section_panel.rs`). The model is the engine's
//! [`Document`]: [`SectionPanel::read`] reads the selection, and every change
//! leaves through the engine's command surface as [`SectionAction`], so a
//! change made here, from the CLI and from an agent are the same change.
//!
//! The controls are drawn by [`section_panel`] on a surface that implements
//! [`SectionHost`]. The panel draws and asks; the surface owns the engine and
//! runs the change, so the panel never touches the document itself.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{DevStatus, Document, Node, NodeId, NodeKind, SECTION_COLORS};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, SharedString};
use serde_json::{json, Value};

use crate::engine::ui;
use crate::theme;

pub use figcraft_engine::devinspect::has_status;

/// The names of the section fill presets ([`SECTION_COLORS`], in its order).
pub const SECTION_COLOR_NAMES: [&str; 8] = [
    "White", "Gray", "Red", "Orange", "Yellow", "Green", "Blue", "Violet",
];

/// Whether the node is a section.
fn is_section(doc: &Document, id: NodeId) -> bool {
    doc.node(id)
        .is_some_and(|node| matches!(node.kind, NodeKind::Section { .. }))
}

/// The one value every selected node shares, or `None` when they differ.
fn common<T: PartialEq>(doc: &Document, ids: &[NodeId], read: impl Fn(&Node) -> T) -> Option<T> {
    let mut values = ids.iter().filter_map(|id| doc.node(*id)).map(&read);
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// The Section controls for one selection.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionPanel {
    /// The selected nodes, in selection order.
    pub ids: Vec<NodeId>,
    /// Whether every selected node is a section.
    pub sections: bool,
    /// Whether the selection is exactly one frame.
    pub single_frame: bool,
    /// The first fill's colour, in hex, when every selected node shares it.
    pub color: Option<String>,
    /// Whether every selected node hides its contents.
    pub hidden: bool,
    /// The handoff status, when every selected node shares it.
    pub status: Option<DevStatus>,
    /// The status control's text: the shared status, "Changed" when edited
    /// since marked ready, or "Mixed" when the selection differs.
    pub status_label: String,
    /// Whether any selected node changed since it was marked ready.
    pub changed: bool,
    /// The last change note, when every selected node shares a non-empty one.
    pub note: Option<String>,
}

impl SectionPanel {
    /// The Section controls for a selection.
    ///
    /// `None` for an empty selection or one whose nodes have no handoff
    /// status: the panel is about frames and sections that can be handed off.
    pub fn read(doc: &Document, selection: &[NodeId]) -> Option<Self> {
        if selection.is_empty() || !selection.iter().all(|id| has_status(doc, *id)) {
            return None;
        }
        let sections = selection.iter().all(|id| is_section(doc, *id));
        let single_frame = selection.len() == 1
            && doc
                .node(selection[0])
                .is_some_and(|node| matches!(node.kind, NodeKind::Frame));
        let color = common(doc, selection, |node| {
            node.fills
                .first()
                .and_then(|paint| paint.solid_color())
                .map(|color| color.to_hex())
        })
        .flatten();
        let hidden = selection
            .iter()
            .all(|id| doc.node(*id).is_some_and(|node| node.hides_contents()));
        let status = common(doc, selection, |node| node.dev_status);
        let status_label = match common(doc, selection, |node| (node.dev_status, node.dev_changed))
        {
            Some((DevStatus::ReadyForDev, true)) => "Changed".to_owned(),
            Some((status, _)) => status.label().to_owned(),
            None => "Mixed".to_owned(),
        };
        let changed = selection.iter().any(|id| {
            doc.node(*id)
                .is_some_and(|node| node.dev_status == DevStatus::ReadyForDev && node.dev_changed)
        });
        let note =
            common(doc, selection, |node| node.dev_note.clone()).filter(|note| !note.is_empty());
        Some(Self {
            ids: selection.to_vec(),
            sections,
            single_frame,
            color,
            hidden,
            status,
            status_label,
            changed,
            note,
        })
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// A change the Section panel can ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum SectionAction {
    /// Write properties straight to the selected nodes (`set_props`).
    SetProps {
        /// The nodes the properties go to.
        ids: Vec<NodeId>,
        /// The properties, in the engine's own spellings.
        props: Value,
    },
    /// Run a registered engine command.
    Run {
        /// The engine's command id.
        command: &'static str,
        /// The command's parameters.
        params: Value,
    },
}

impl SectionAction {
    /// Give the selected sections one fill colour.
    pub fn set_color(ids: &[NodeId], hex: &str) -> Self {
        Self::SetProps {
            ids: ids.to_vec(),
            props: json!({ "fills": [format!("#{hex}")] }),
        }
    }

    /// Hide the selected sections' contents.
    pub fn hide_contents(ids: &[NodeId]) -> Self {
        Self::Run {
            command: "section.toggleContents",
            params: json!({ "ids": ids, "hidden": true }),
        }
    }

    /// Show the selected sections' contents again.
    pub fn show_contents(ids: &[NodeId]) -> Self {
        Self::Run {
            command: "section.toggleContents",
            params: json!({ "ids": ids, "hidden": false }),
        }
    }

    /// Mark every selected node with a handoff status.
    pub fn set_status(ids: &[NodeId], status: DevStatus) -> Self {
        Self::SetProps {
            ids: ids.to_vec(),
            props: json!({ "devStatus": status.id() }),
        }
    }

    /// Resolve a changed status, optionally saying why.
    pub fn resolve(ids: &[NodeId], reason: &str) -> Self {
        let reason = reason.trim();
        let params = if reason.is_empty() {
            json!({ "ids": ids })
        } else {
            json!({ "ids": ids, "reason": reason })
        };
        Self::Run {
            command: "dev.resolveChange",
            params,
        }
    }

    /// Resize the selected frames to fit their contents.
    pub fn resize_to_fit(ids: &[NodeId]) -> Self {
        Self::Run {
            command: "object.resizeToFit",
            params: json!({ "ids": ids }),
        }
    }

    /// The engine command this action runs, when it is a command.
    pub fn command(&self) -> Option<(&str, Value)> {
        match self {
            Self::Run { command, params } => Some((command, params.clone())),
            Self::SetProps { .. } => None,
        }
    }

    /// The properties this action writes, when it writes properties.
    pub fn props(&self) -> Option<Value> {
        match self {
            Self::SetProps { props, .. } => Some(props.clone()),
            Self::Run { .. } => None,
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface that hosts the Section panel must be able to do.
pub trait SectionHost: Sized + 'static {
    /// Run a change through the engine.
    fn run_section_action(&mut self, action: SectionAction, cx: &mut Context<Self>);
}

/// The panel's own state. Presentation only: never in the document.
#[derive(Default)]
pub struct SectionPanelState {
    /// The reason being typed for a Resolve.
    reason: String,
}

/// Draw the Section controls.
///
/// `None` when the selection has no Section controls. The body mirrors
/// figcraft's section panel: colours and hiding for sections, the status
/// control unless the selection is one frame, Resolve (or the last change
/// note), and Resize to fit.
pub fn section_panel<T: SectionHost>(
    panel: Option<&SectionPanel>,
    state: &Rc<RefCell<SectionPanelState>>,
    cx: &mut Context<T>,
) -> Option<AnyElement> {
    let panel = panel?;
    let mut body = div().flex().flex_col().px(px(14.0)).py(px(12.0)).gap_2();
    if panel.sections {
        body = body.child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("Section color"),
        );
        body = body.child(color_row(panel, cx));
        body = body.child(hide_contents_row(panel, cx));
    }
    if !panel.single_frame {
        body = body.child(status_row(panel, cx));
    }
    if panel.changed {
        body = body.child(resolve_row(panel, state, cx));
    } else if let Some(note) = panel.note.as_deref() {
        body = body.child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(SharedString::from(format!("Last change: {note}"))),
        );
    }
    if !panel.single_frame {
        let ids = panel.ids.clone();
        body = body.child(
            ui::button("section-resize-to-fit", "Resize to fit", ui::Tone::Quiet).on_click(
                cx.listener(move |host, _, _, cx| {
                    host.run_section_action(SectionAction::resize_to_fit(&ids), cx);
                }),
            ),
        );
    }
    body = body.child(
        div()
            .h(px(1.0))
            .w_full()
            .border_b_1()
            .border_color(rgb(theme::tokens_now().border)),
    );
    Some(body.into_any_element())
}

/// A hex colour as a packed RGB, for painting a swatch.
fn hex_rgb(hex: &str) -> u32 {
    u32::from_str_radix(hex.get(..6).unwrap_or(hex), 16).unwrap_or(0)
}

/// The section colour presets, the current one ringed.
fn color_row<T: SectionHost>(panel: &SectionPanel, cx: &mut Context<T>) -> AnyElement {
    let mut row = swiftui_rs::prelude::HStack::new()
        .spacing(8.0)
        .overflow_visible();
    for (name, (light, _dark)) in SECTION_COLOR_NAMES.into_iter().zip(SECTION_COLORS) {
        let hex = light.to_hex();
        let selected = panel.color.as_deref() == Some(hex.as_str());
        let ids = panel.ids.clone();
        let swatch = div()
            .id(SharedString::from(format!("section-color-{name}")))
            .w(px(18.0))
            .h(px(18.0))
            .rounded_md()
            .bg(rgb(hex_rgb(&hex)))
            .border_2()
            .border_color(rgb(if selected {
                theme::tokens_now().text
            } else {
                theme::tokens_now().border
            }))
            .cursor_pointer()
            .on_click(cx.listener(move |host, _, _, cx| {
                host.run_section_action(SectionAction::set_color(&ids, &hex), cx);
            }));
        row = row.child(swatch);
    }
    row.into_any_element()
}

/// The hide-contents toggle.
fn hide_contents_row<T: SectionHost>(panel: &SectionPanel, cx: &mut Context<T>) -> AnyElement {
    let ids = panel.ids.clone();
    ui::checkbox("section-hide-contents", "Hide contents", Some(panel.hidden))
        .on_click(cx.listener(move |host, hide: &bool, _, cx| {
            let action = if *hide {
                SectionAction::hide_contents(&ids)
            } else {
                SectionAction::show_contents(&ids)
            };
            host.run_section_action(action, cx);
        }))
        .into_any_element()
}

/// The handoff status, picked from a menu with the current one checked.
fn status_row<T: SectionHost>(panel: &SectionPanel, cx: &mut Context<T>) -> AnyElement {
    let options = DevStatus::ALL
        .into_iter()
        .map(|status| {
            let ids = panel.ids.clone();
            ui::option(
                format!("section-status-{}", status.id()),
                status.label(),
                move |host: &mut T, cx| {
                    host.run_section_action(SectionAction::set_status(&ids, status), cx)
                },
            )
            .checked(panel.status == Some(status))
        })
        .collect();
    swiftui_rs::prelude::VStack::new()
        .spacing(4.0)
        .stretch()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("Status"),
        )
        .child(ui::dropdown(
            "section-status",
            panel.status_label.clone(),
            options,
            cx,
        ))
        .into_any_element()
}

/// The reason field and Resolve, for a status changed since marked ready. Enter in the field
/// resolves, as the button does.
fn resolve_row<T: SectionHost>(
    panel: &SectionPanel,
    state: &Rc<RefCell<SectionPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let resolve = {
        let state = Rc::clone(state);
        let ids = panel.ids.clone();
        move |host: &mut T, cx: &mut Context<T>| {
            let reason = std::mem::take(&mut state.borrow_mut().reason);
            host.run_section_action(SectionAction::resolve(&ids, &reason), cx);
            cx.notify();
        }
    };
    let typing = Rc::clone(state);
    let shown = state.borrow().reason.clone();
    let field = ui::text_field(
        "section-reason",
        &shown,
        "Why it changed",
        move |_: &mut T, text: &str, _| typing.borrow_mut().reason = text.to_owned(),
        cx,
    )
    .on_enter(resolve.clone());
    let button = ui::button("section-resolve", "Resolve", ui::Tone::Quiet)
        .on_click(cx.listener(move |host, _, _, cx| resolve(host, cx)));
    swiftui_rs::prelude::VStack::new()
        .spacing(4.0)
        .stretch()
        .child(field)
        .child(button)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document with `count` frames on one page.
    fn document_with_frames(count: usize) -> (Document, Vec<NodeId>) {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let ids = (0..count)
            .map(|_| {
                doc.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 100.0)
                    .expect("a frame")
            })
            .collect();
        (doc, ids)
    }

    // ── The model ────────────────────────────────────────────────────────────

    #[test]
    fn an_empty_selection_has_no_section_panel() {
        let (doc, _) = document_with_frames(1);
        assert!(SectionPanel::read(&doc, &[]).is_none());
    }

    #[test]
    fn the_panel_reads_a_shared_status_and_note() {
        let (mut doc, ids) = document_with_frames(2);
        for id in &ids {
            let node = doc.node_mut(*id).expect("the node");
            node.dev_status = DevStatus::ReadyForDev;
            node.dev_note = "type swap".to_owned();
        }
        let panel = SectionPanel::read(&doc, &ids).expect("a panel");
        assert_eq!(panel.status, Some(DevStatus::ReadyForDev));
        assert_eq!(panel.status_label, DevStatus::ReadyForDev.label());
        assert_eq!(panel.note.as_deref(), Some("type swap"));
        assert!(!panel.sections, "frames are not sections");
        assert!(!panel.single_frame, "two frames are not one");
    }

    #[test]
    fn a_mixed_status_reads_none_and_says_mixed() {
        let (mut doc, ids) = document_with_frames(2);
        doc.node_mut(ids[0]).expect("the node").dev_status = DevStatus::ReadyForDev;
        let panel = SectionPanel::read(&doc, &ids).expect("a panel");
        assert_eq!(panel.status, None);
        assert_eq!(panel.status_label, "Mixed");
    }

    #[test]
    fn a_ready_frame_changed_since_is_labelled_changed() {
        let (mut doc, ids) = document_with_frames(1);
        let node = doc.node_mut(ids[0]).expect("the node");
        node.dev_status = DevStatus::ReadyForDev;
        node.dev_changed = true;
        let panel = SectionPanel::read(&doc, &ids).expect("a panel");
        assert!(panel.changed);
        assert_eq!(panel.status_label, "Changed");
        assert!(panel.single_frame);
    }

    #[test]
    fn an_empty_note_reads_as_no_note() {
        let (doc, ids) = document_with_frames(1);
        let panel = SectionPanel::read(&doc, &ids).expect("a panel");
        assert_eq!(panel.note, None);
    }

    // ── The commands ─────────────────────────────────────────────────────────

    #[test]
    fn a_colour_change_writes_the_fill() {
        let (_, ids) = document_with_frames(1);
        let action = SectionAction::set_color(&ids, "ff0000");
        assert_eq!(action.props(), Some(json!({ "fills": ["#ff0000"] })));
        assert!(action.command().is_none());
    }

    #[test]
    fn hiding_contents_runs_the_section_command() {
        let (_, ids) = document_with_frames(1);
        let action = SectionAction::hide_contents(&ids);
        let (command, params) = action.command().expect("a command");
        assert_eq!(command, "section.toggleContents");
        assert_eq!(params["hidden"], json!(true));
        assert_eq!(params["ids"], json!(ids));
    }

    #[test]
    fn showing_contents_sends_the_other_hidden_flag() {
        let (_, ids) = document_with_frames(1);
        let action = SectionAction::show_contents(&ids);
        let (command, params) = action.command().expect("a command");
        assert_eq!(command, "section.toggleContents");
        assert_eq!(params["hidden"], json!(false));
    }

    #[test]
    fn a_status_change_writes_the_status_id() {
        let (_, ids) = document_with_frames(1);
        let action = SectionAction::set_status(&ids, DevStatus::ReadyForDev);
        assert_eq!(
            action.props(),
            Some(json!({ "devStatus": DevStatus::ReadyForDev.id() }))
        );
    }

    #[test]
    fn resolving_without_a_reason_omits_it() {
        let (_, ids) = document_with_frames(1);
        let action = SectionAction::resolve(&ids, "   ");
        let (command, params) = action.command().expect("a command");
        assert_eq!(command, "dev.resolveChange");
        assert!(params.get("reason").is_none());
        assert_eq!(params["ids"], json!(ids));
    }

    #[test]
    fn resolving_carries_the_trimmed_reason() {
        let (_, ids) = document_with_frames(1);
        let (_, params) = SectionAction::resolve(&ids, "  type swap  ")
            .command()
            .expect("a command");
        assert_eq!(params["reason"], json!("type swap"));
    }

    #[test]
    fn resizing_runs_the_object_command() {
        let (_, ids) = document_with_frames(1);
        let action = SectionAction::resize_to_fit(&ids);
        let (command, params) = action.command().expect("a command");
        assert_eq!(command, "object.resizeToFit");
        assert_eq!(params["ids"], json!(ids));
    }

    /// A host that draws the panel and records what it asks the engine for.
    struct Host {
        panel: SectionPanel,
        state: Rc<RefCell<SectionPanelState>>,
        asked: Vec<SectionAction>,
    }

    impl SectionHost for Host {
        fn run_section_action(&mut self, action: SectionAction, _: &mut Context<Self>) {
            self.asked.push(action);
        }
    }

    impl gpui::Render for Host {
        fn render(&mut self, _: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
            let state = Rc::clone(&self.state);
            div()
                .w(px(240.0))
                .children(section_panel(Some(&self.panel.clone()), &state, cx))
        }
    }

    /// The panel's controls are drawn and Resolve asks the engine to resolve the change.
    #[gpui::test]
    fn resolve_in_the_window_runs_the_resolve_command(cx: &mut gpui::TestAppContext) {
        let (mut doc, ids) = document_with_frames(1);
        let node = doc.node_mut(ids[0]).expect("the node");
        node.dev_status = DevStatus::ReadyForDev;
        node.dev_changed = true;
        let panel = SectionPanel::read(&doc, &ids).expect("a panel");
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host {
            panel,
            state: Rc::new(RefCell::new(SectionPanelState::default())),
            asked: Vec::new(),
        });
        root.update(window, |_, cx| cx.notify());
        window.run_until_parked();
        assert!(window.debug_bounds("section-reason").is_some());
        let button = window
            .debug_bounds("section-resolve")
            .expect("the Resolve button");
        window.simulate_click(button.center(), gpui::Modifiers::none());
        window.run_until_parked();
        let asked = root.read_with(window, |host, _| host.asked.clone());
        let command = asked
            .first()
            .and_then(SectionAction::command)
            .map(|c| c.0.to_owned());
        assert_eq!(command.as_deref(), Some("dev.resolveChange"));
    }
}
