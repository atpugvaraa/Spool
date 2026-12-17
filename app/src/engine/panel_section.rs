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
use gpui::{
    div, prelude::*, px, rgb, AnyElement, Context, FocusHandle, KeyDownEvent, SharedString,
};
use serde_json::{json, Value};

use crate::inspector::draft::{KeyOutcome, TextDraft};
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
    /// Whether the status menu is open.
    status_open: bool,
    /// The reason being typed for a Resolve.
    reason: Option<TextDraft>,
    /// The keyboard focus the reason field takes.
    reason_focus: Option<FocusHandle>,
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
        body = body.child(status_row(panel, state, cx));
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
            div()
                .id(SharedString::from("section-resize-to-fit"))
                .flex()
                .items_center()
                .justify_center()
                .px(px(8.0))
                .py(px(6.0))
                .rounded_md()
                .bg(rgb(theme::tokens_now().field))
                .cursor_pointer()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text))
                .hover(|style| style.bg(rgb(theme::BORDER_SOFT)))
                .on_click(cx.listener(move |host, _, _, cx| {
                    host.run_section_action(SectionAction::resize_to_fit(&ids), cx);
                }))
                .child("Resize to fit"),
        );
    }
    body = body.child(
        div()
            .h(px(1.0))
            .w_full()
            .border_b_1()
            .border_color(rgb(theme::BORDER_SOFT)),
    );
    Some(body.into_any_element())
}

/// A hex colour as a packed RGB, for painting a swatch.
fn hex_rgb(hex: &str) -> u32 {
    u32::from_str_radix(hex.get(..6).unwrap_or(hex), 16).unwrap_or(0)
}

/// The section colour presets, the current one ringed.
fn color_row<T: SectionHost>(panel: &SectionPanel, cx: &mut Context<T>) -> AnyElement {
    let mut row = div().flex().items_center().gap_2();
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
                theme::BORDER_SOFT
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
    let hidden = panel.hidden;
    div()
        .id(SharedString::from("section-hide-contents"))
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text))
        .on_click(cx.listener(move |host, _, _, cx| {
            let action = if hidden {
                SectionAction::show_contents(&ids)
            } else {
                SectionAction::hide_contents(&ids)
            };
            host.run_section_action(action, cx);
        }))
        .child(if hidden { "☑" } else { "☐" })
        .child("Hide contents")
        .into_any_element()
}

/// The handoff status control, with its menu open in place.
fn status_row<T: SectionHost>(
    panel: &SectionPanel,
    state: &Rc<RefCell<SectionPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let open = state.borrow().status_open;
    let toggle = Rc::clone(state);
    let mut column = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child("Status"),
        )
        .child(
            div()
                .id(SharedString::from("section-status"))
                .flex()
                .items_center()
                .justify_between()
                .px(px(8.0))
                .py(px(6.0))
                .rounded_md()
                .bg(rgb(theme::tokens_now().bg))
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT))
                .cursor_pointer()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text))
                .on_click(cx.listener(move |_host, _, _, cx| {
                    let mut state = toggle.borrow_mut();
                    state.status_open = !state.status_open;
                    drop(state);
                    cx.notify();
                }))
                .child(SharedString::from(panel.status_label.clone()))
                .child(if open { "−" } else { "＋" }),
        );
    if open {
        for status in DevStatus::ALL {
            let current = panel.status == Some(status);
            let ids = panel.ids.clone();
            let close = Rc::clone(state);
            column = column.child(
                div()
                    .id(SharedString::from(format!(
                        "section-status-{}",
                        status.id()
                    )))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded_md()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .hover(|style| style.bg(rgb(theme::tokens_now().field)))
                    .on_click(cx.listener(move |host, _, _, cx| {
                        host.run_section_action(SectionAction::set_status(&ids, status), cx);
                        close.borrow_mut().status_open = false;
                        cx.notify();
                    }))
                    .child(if current { "✓" } else { "" })
                    .child(SharedString::from(status.label())),
            );
        }
    }
    column.into_any_element()
}

/// The reason field and Resolve, for a status changed since marked ready.
fn resolve_row<T: SectionHost>(
    panel: &SectionPanel,
    state: &Rc<RefCell<SectionPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let focus = {
        let mut state = state.borrow_mut();
        state
            .reason_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    };
    let shown = {
        let mut state = state.borrow_mut();
        state
            .reason
            .get_or_insert_with(|| TextDraft::new(String::new(), false))
            .text()
            .to_owned()
    };
    let hint = shown.is_empty();
    let ids = panel.ids.clone();
    let typing = Rc::clone(state);
    let field = div()
        .id(SharedString::from("section-reason"))
        .flex()
        .items_center()
        .px(px(8.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(if hint {
            rgb(theme::tokens_now().text_tertiary)
        } else {
            rgb(theme::tokens_now().text_secondary)
        })
        .cursor_text()
        .track_focus(&focus)
        .on_key_down(cx.listener(move |host, event: &KeyDownEvent, _window, cx| {
            let key = event.keystroke.key.as_str();
            // Enter resolves; the typed reason stays a draft until then.
            if key == "enter" || key == "return" {
                let reason = typing
                    .borrow_mut()
                    .reason
                    .take()
                    .map(|draft| draft.text().to_owned())
                    .unwrap_or_default();
                host.run_section_action(SectionAction::resolve(&ids, &reason), cx);
                cx.notify();
                return;
            }
            // A shortcut is not text: it belongs to the editor.
            if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
                return;
            }
            let mut state = typing.borrow_mut();
            let Some(draft) = state.reason.as_mut() else {
                return;
            };
            let typed = event
                .keystroke
                .key_char
                .as_deref()
                .filter(|typed| typed.chars().count() == 1);
            let handled = match typed {
                Some(typed) => {
                    draft.insert(typed);
                    true
                }
                None if key == "space" => {
                    draft.insert(" ");
                    true
                }
                None => matches!(draft.handle_field_key(key), KeyOutcome::Consumed),
            };
            drop(state);
            if handled {
                cx.notify();
                cx.stop_propagation();
            }
        }))
        .child(if hint {
            "Why it changed".to_owned()
        } else {
            shown
        });
    let resolving = Rc::clone(state);
    let ids = panel.ids.clone();
    let button = div()
        .id(SharedString::from("section-resolve"))
        .flex()
        .items_center()
        .justify_center()
        .px(px(8.0))
        .py(px(6.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().field))
        .cursor_pointer()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text))
        .hover(|style| style.bg(rgb(theme::BORDER_SOFT)))
        .on_click(cx.listener(move |host, _, _, cx| {
            let reason = resolving
                .borrow_mut()
                .reason
                .take()
                .map(|draft| draft.text().to_owned())
                .unwrap_or_default();
            host.run_section_action(SectionAction::resolve(&ids, &reason), cx);
            cx.notify();
        }))
        .child("Resolve");
    div()
        .flex()
        .flex_col()
        .gap_1()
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
}
