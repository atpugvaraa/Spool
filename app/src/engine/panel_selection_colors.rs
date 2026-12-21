//! Selection colours: the colours the selected layers use, gathered in one panel.
//!
//! # What this module owns
//!
//! Two things, in one file because they are one thing:
//!
//! 1. **The model.** [`SelectionColorsModel`] reads the engine's [`Document`]
//!    and turns the selection's paints into what the panel shows, and
//!    [`SelectionColorsAction`] turns a change into the engine's own command.
//! 2. **The panel.** [`section`] draws that model and asks the engine for the
//!    changes the user makes.
//!
//! # The reference
//!
//! figcraft's `crates/ui-egui/src/panels/selection_colors.rs` is the
//! specification: the same rows, in the same order, with the same labels, the
//! same defaults, the same empty state and the same enable/disable behaviour.
//! The colours themselves are the engine's own groups: `collect` walks the
//! selection and its descendants, groups paint slots that share a paint, and
//! folds each group's style and variable into the row. The panel does not
//! rediscover any of that; it shows what the engine found.
//!
//! # The rows
//!
//! One row per distinct paint:
//!
//! - the swatch, which opens the colour picker for the row's slots;
//! - the hex field for a solid colour, or the style's/variable's name when the
//!   row is linked (a linked name opens the style picker, as in figcraft);
//! - the opacity field, as a percentage;
//! - the styles button, the detach button when the row is linked, and the
//!   "select layers with this color" button.
//!
//! Three rows are listed at first; a longer list waits behind "See all n
//! colors", which stays open while the same layers stay selected.
//!
//! # What is not here, and why
//!
//! figcraft scrubs the opacity by dragging and caches the row list in egui's
//! temporary data. The list is cached here too ([`SelectionColorsState`]
//! freezes the rows for the length of an interaction, so a live edit cannot
//! reshuffle the rows under the pointer), but opacity is typed rather than
//! scrubbed: GPUI has no shared scrub widget, and a drag would need a gesture
//! the host owns. The host trait is the place that would grow.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::color::{Color, Paint, PaintKind};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::selection_colors::{collect, PaintTarget};
use figcraft_engine::Session;
use gpui::prelude::*;
use gpui::{div, px, rgb, rgba, AnyElement, Context, Div, Hsla, SharedString};
use serde_json::{json, Value};

use crate::engine::ui;
use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// Words and numbers
// ═══════════════════════════════════════════════════════════════════════════

/// Rows listed before "See all n colors" stands in for the rest.
pub const FIRST_ROWS: usize = 3;

/// The tallest the row list grows before it scrolls.
pub const MAX_ROWS_HEIGHT: f32 = 240.0;

/// The height of one row.
pub const ROW_HEIGHT: f32 = 32.0;

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// One colour of the selection, and every paint slot that uses it.
///
/// The slot list is the engine's: a target names a paint slot rather than a
/// colour, so a live edit cannot capture another slot whose colour happens to
/// become equal.
#[derive(Clone, Debug, PartialEq)]
pub struct SelectionColorRow {
    /// The paint every target in this row uses.
    pub paint: Paint,
    /// The colour style the paint is linked to, when it is.
    pub style: Option<String>,
    /// The colour variable the paint is bound to, when it is.
    pub variable: Option<String>,
    /// The style's name, resolved from its stored id.
    pub style_name: Option<String>,
    /// The variable's name, resolved from its stored id.
    pub variable_name: Option<String>,
    /// The paint slots that share this paint.
    pub targets: Vec<PaintTarget>,
}

impl SelectionColorRow {
    /// The name of the style or variable linked to the row, when one is.
    ///
    /// The style wins, as in figcraft: a paint cannot be linked to both, and
    /// the style is the one the row's detach button names.
    pub fn linked_name(&self) -> Option<&str> {
        self.style_name.as_deref().or(self.variable_name.as_deref())
    }

    /// The row's solid colour as the engine spells it, if it is solid.
    ///
    /// `solid_color` folds the paint's opacity into the alpha, exactly as the
    /// engine's own swatch does.
    pub fn hex(&self) -> Option<String> {
        self.paint.solid_color().map(|color| color.to_hex())
    }

    /// The opacity, as the percentage the field shows.
    pub fn opacity_percent(&self) -> f32 {
        self.paint.opacity * 100.0
    }

    /// What the row's value field shows: the linked name, else the hex, else
    /// the paint's own name.
    pub fn label(&self) -> String {
        if let Some(name) = self.linked_name() {
            return name.to_owned();
        }
        match self.hex() {
            Some(hex) => hex,
            None => paint_name(&self.paint),
        }
    }

    /// The detach button's label: what detaching would unlink.
    pub fn detach_label(&self) -> &'static str {
        if self.style.is_some() {
            "Detach style"
        } else {
            "Detach variable"
        }
    }
}

/// A paint as the panel names it: `FF0000`, `FF0000 50%`, `Gradient`, `Image`,
/// `Pattern`.
///
/// figcraft's `widgets::paint_name`, word for word, so the two panels call the
/// same paint the same thing.
pub fn paint_name(paint: &Paint) -> String {
    match &paint.kind {
        PaintKind::Solid { color } => {
            let hex = color.to_hex();
            let alpha = color.a * paint.opacity;
            if alpha < 0.999 {
                format!("{hex} {}%", (alpha * 100.0).round())
            } else {
                hex
            }
        }
        PaintKind::Gradient(_) => "Gradient".to_owned(),
        PaintKind::Image(_) => "Image".to_owned(),
        PaintKind::Pattern(_) => "Pattern".to_owned(),
    }
}

/// A percentage as the field spells it: `100%`, `70%`, `99.9%`.
///
/// One decimal at most, and no trailing `.0`: a field that says `100.0%` for an
/// untouched paint is a field that looks edited.
pub fn percent_text(percent: f32) -> String {
    let rounded = (percent * 10.0).round() / 10.0;
    if (rounded - rounded.trunc()).abs() < f32::EPSILON {
        format!("{}%", rounded as i64)
    } else {
        format!("{rounded:.1}%")
    }
}

/// The selection's colours, as the panel shows them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SelectionColorsModel {
    /// The layers the model was read for.
    pub ids: Vec<NodeId>,
    /// One row per distinct paint, in the engine's order.
    pub rows: Vec<SelectionColorRow>,
    /// Whether any selected layer has children.
    ///
    /// One colour shows the section only when one does: measured in Figma, a
    /// frame's own fill and its children's fill are two reasons to look, while
    /// a lone rectangle has one colour and no reason for a list.
    pub has_children: bool,
    /// Whether a gesture holds the document while the panel draws.
    pub interaction: InteractionLock,
}

impl SelectionColorsModel {
    /// The selection's colours, read from the engine's document.
    pub fn read(doc: &Document, selection: &[NodeId], interaction: InteractionLock) -> Self {
        let rows = collect(doc, selection)
            .into_iter()
            .map(|color| SelectionColorRow {
                style_name: color
                    .style
                    .as_deref()
                    .and_then(|id| doc.style(id))
                    .map(|style| style.name.clone()),
                variable_name: color
                    .variable
                    .as_deref()
                    .and_then(|id| doc.variables.get_by_id(id))
                    .map(|variable| variable.name.clone()),
                paint: color.paint,
                style: color.style,
                variable: color.variable,
                targets: color.targets,
            })
            .collect();
        let has_children = selection
            .iter()
            .any(|id| doc.node(*id).is_some_and(|node| !node.children.is_empty()));
        Self {
            ids: selection.to_vec(),
            rows,
            has_children,
            interaction,
        }
    }

    /// Whether the section shows at all.
    pub fn is_visible(&self) -> bool {
        shows(&self.rows, self.has_children)
    }

    /// The rows listed before "See all".
    pub fn first_rows(&self) -> &[SelectionColorRow] {
        &self.rows[..self.rows.len().min(FIRST_ROWS)]
    }
}

/// Whether a list of rows is worth a section.
///
/// figcraft's rule: two distinct colours show it, and one colour does too when
/// a selected layer has children (frame, group, component, instance).
pub fn shows(rows: &[SelectionColorRow], has_children: bool) -> bool {
    rows.len() >= 2 || (rows.len() == 1 && has_children)
}

// ═══════════════════════════════════════════════════════════════════════════
// Reading the interaction
// ═══════════════════════════════════════════════════════════════════════════

/// Whether a gesture holds the document while the panel draws.
///
/// An enum rather than a `bool` parameter: a call site that reads `true` says
/// nothing about what is true, and this panel has exactly two states.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InteractionLock {
    /// Nothing is being dragged: the panel edits.
    #[default]
    Idle,
    /// A gesture is live: the panel draws but does not edit.
    Live,
}

impl InteractionLock {
    /// The lock of an engine session.
    pub fn of(session: &Session) -> Self {
        match session.ds() {
            Ok(ds) if ds.interaction.is_some() => Self::Live,
            _ => Self::Idle,
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// Writing
// ═══════════════════════════════════════════════════════════════════════════

/// The paint a typed hex means.
///
/// figcraft's rule: the hex is the solid colour, with its alpha moved into the
/// paint's opacity when the hex carries one, so `#FF000080` is a red at 50%
/// rather than a red whose kind hides the transparency.
pub fn paint_with_hex(paint: &Paint, text: &str) -> Option<Paint> {
    let color = Color::from_hex_or_name(text.trim())?;
    let mut paint = paint.clone();
    paint.kind = PaintKind::Solid {
        color: color.with_alpha(1.0),
    };
    if color.a < 1.0 {
        paint.opacity = color.a;
    }
    Some(paint)
}

/// The paint a typed opacity percentage means, clamped to the engine's range.
pub fn paint_with_opacity(paint: &Paint, percent: f64) -> Paint {
    let mut paint = paint.clone();
    paint.opacity = (percent / 100.0).clamp(0.0, 1.0) as f32;
    paint
}

/// A percentage a field can hold.
fn percent_value(text: &str) -> Option<f64> {
    let value: f64 = text.trim().trim_end_matches('%').trim().parse().ok()?;
    value.is_finite().then_some(value)
}

/// A change the panel asks the engine for.
#[derive(Clone, Debug, PartialEq)]
#[expect(
    clippy::large_enum_variant,
    reason = "short-lived UI actions; boxing the paint would add indirection to every match"
)]
pub enum SelectionColorsAction {
    /// Set one row's paint on every slot that uses it.
    SetPaint {
        /// The slots the paint belongs to.
        targets: Vec<PaintTarget>,
        /// The paint to write.
        paint: Paint,
    },
    /// Unlink the row's colour style or variable, keeping its value.
    DetachColor {
        /// The slots to unlink.
        targets: Vec<PaintTarget>,
    },
    /// Select the layers that own the row's paint slots.
    SelectColor {
        /// The slots whose layers are selected.
        targets: Vec<PaintTarget>,
    },
    /// Open the colour picker for the row's slots.
    OpenColorPicker {
        /// The slots the picker edits.
        targets: Vec<PaintTarget>,
    },
    /// Open the style picker for the row's slots.
    OpenStylePicker {
        /// The slots the picker edits.
        targets: Vec<PaintTarget>,
    },
}

impl SelectionColorsAction {
    /// The engine command this action is, when it is one.
    ///
    /// The two picker actions are not engine commands: they open a surface the
    /// host owns, and the host runs what that surface commits.
    pub fn command(&self) -> Option<(String, Value)> {
        match self {
            Self::SetPaint { targets, paint } => Some((
                "selection.setPaint".to_owned(),
                json!({ "targets": targets, "paint": paint }),
            )),
            Self::DetachColor { targets } => Some((
                "selection.detachColor".to_owned(),
                json!({ "targets": targets }),
            )),
            Self::SelectColor { targets } => Some((
                "selection.selectColor".to_owned(),
                json!({ "targets": targets }),
            )),
            Self::OpenColorPicker { .. } | Self::OpenStylePicker { .. } => None,
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel's own state
// ═══════════════════════════════════════════════════════════════════════════

/// Which field of a row is being typed into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorRowField {
    /// The hex text.
    Hex,
    /// The opacity percentage.
    Opacity,
}

/// A field being typed into.
///
/// A buffer, not a second copy of the paint: the value becomes real only when
/// Enter hands it to the engine as one semantic operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorRowDraft {
    /// The row being edited.
    pub row: usize,
    /// Which field of it.
    pub field: ColorRowField,
    /// The text as typed.
    pub text: TextDraft,
}

/// The rows as they were when an interaction began.
///
/// A drag replaces the document snapshot every frame; keeping the rows it
/// started with stops the list reshuffling under the pointer mid-gesture.
#[derive(Clone, Debug)]
struct FrozenRows {
    ids: Vec<NodeId>,
    rows: Vec<SelectionColorRow>,
}

/// The panel's own state. Presentation only: never in the document.
#[derive(Clone, Debug, Default)]
pub struct SelectionColorsState {
    /// The selection the full list was opened for.
    opened_for: Option<Vec<NodeId>>,
    /// The field being typed into, if one is.
    pub draft: Option<ColorRowDraft>,
    /// The rows an interaction is holding still, if one is.
    frozen: Option<FrozenRows>,
}

impl SelectionColorsState {
    /// The state a panel starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Notice which layers the panel is being drawn for.
    ///
    /// "See all" holds only while the same selection stays: another selection
    /// starts short again, and so does the same selection re-made after an
    /// empty one. A typed field is closed for the same reason: it was opened
    /// on a row that may no longer be there.
    pub fn observe(&mut self, ids: &[NodeId]) {
        if self.opened_for.as_deref() != Some(ids) {
            self.opened_for = None;
            self.draft = None;
        }
    }

    /// Whether "See all" has been opened for this selection.
    pub fn is_all_open(&self, ids: &[NodeId]) -> bool {
        self.opened_for.as_deref() == Some(ids)
    }

    /// Open the full list for this selection.
    pub fn open_all(&mut self, ids: &[NodeId]) {
        self.opened_for = Some(ids.to_vec());
    }

    /// The rows to list, frozen for the length of an interaction.
    ///
    /// During a gesture the rows are the ones the gesture started with; a
    /// cold cache lists nothing rather than discovering paints mid-drag, which
    /// is figcraft's rule too. When no gesture is live the rows are the
    /// document's, and the cache is refreshed for the next one.
    pub fn rows_for(&mut self, model: &SelectionColorsModel) -> Vec<SelectionColorRow> {
        match model.interaction {
            InteractionLock::Idle => {
                self.frozen = Some(FrozenRows {
                    ids: model.ids.clone(),
                    rows: model.rows.clone(),
                });
                model.rows.clone()
            }
            InteractionLock::Live => match &self.frozen {
                Some(frozen) if frozen.ids == model.ids => frozen.rows.clone(),
                _ => Vec::new(),
            },
        }
    }

    /// Start typing into one field of one row.
    pub fn begin_draft(&mut self, row: usize, field: ColorRowField, text: String) {
        self.draft = Some(ColorRowDraft {
            row,
            field,
            text: TextDraft::selected(text),
        });
    }

    /// Give up the field being typed into.
    ///
    /// Returns whether anything was given up, so the Escape ladder knows the
    /// key was consumed.
    pub fn cancel(&mut self) -> bool {
        self.draft.take().is_some()
    }

    /// Handle one keystroke.
    ///
    /// Enter commits what was typed as one paint change, Escape abandons it,
    /// and every other key is the buffer's own grammar.
    pub fn handle_key(
        &mut self,
        key: &str,
        model: &SelectionColorsModel,
    ) -> Option<SelectionColorsAction> {
        let draft = self.draft.as_mut()?;
        match draft.text.handle_key(key) {
            KeyOutcome::Commit => {
                let draft = self.draft.take()?;
                let row = model.rows.get(draft.row)?;
                let paint = match draft.field {
                    ColorRowField::Hex => paint_with_hex(&row.paint, draft.text.text())?,
                    ColorRowField::Opacity => {
                        paint_with_opacity(&row.paint, percent_value(draft.text.text())?)
                    }
                };
                Some(SelectionColorsAction::SetPaint {
                    targets: row.targets.clone(),
                    paint,
                })
            }
            KeyOutcome::Cancel => {
                self.draft = None;
                None
            }
            KeyOutcome::Consumed | KeyOutcome::Ignored => None,
        }
    }
}

impl SelectionColorsState {
    /// Whether a field is open, so a host's key ladder can claim Escape.
    pub fn is_busy(&self) -> bool {
        self.draft.is_some()
    }
}

/// The shared state the Inspector holds for the section.
pub type SelectionColorsStateHandle = Rc<RefCell<SelectionColorsState>>;

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface hosting the panel must be able to do.
///
/// The panel draws and asks; the surface owns the engine and the picker
/// surfaces. It never touches the document itself, so the engine's command
/// surface stays the one operation boundary.
pub trait SelectionColorsHost: Sized + 'static {
    /// Run one change: an engine command, or open a picker the host owns.
    fn run_selection_colors_action(
        &mut self,
        action: SelectionColorsAction,
        cx: &mut Context<Self>,
    );
}

/// A paint's swatch colour: its solid colour, or a neutral for the kinds that
/// are not one (a gradient or image has no single colour to show).
fn swatch(paint: &Paint) -> Hsla {
    match paint.solid_color() {
        Some(c) => {
            let [r, g, b, a] = c.to_rgba8();
            Hsla::from(rgba(
                (u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | u32::from(a),
            ))
        }
        None => Hsla::from(rgb(theme::tokens_now().hover)),
    }
}

/// One small text button: quiet until hovered, dimmed while a gesture is live.
fn button(id: &'static str, text: impl Into<SharedString>, live: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(22.0))
        .px(px(6.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_xs()
        .text_color(rgb(if live {
            theme::tokens_now().text_tertiary
        } else {
            theme::tokens_now().text_secondary
        }))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(text.into())
}

/// One closed editable field: the value it shows.
fn field(id: &'static str, text: impl Into<SharedString>, live: bool) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .h(px(22.0))
        .px(px(6.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_xs()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_color(rgb(if live {
            theme::tokens_now().text_tertiary
        } else {
            theme::tokens_now().text_secondary
        }))
        .child(text.into())
}

/// One row of the list: swatch, value, opacity, and the row's buttons.
fn row_view<T: SelectionColorsHost>(
    index: usize,
    row: &SelectionColorRow,
    model: &SelectionColorsModel,
    state: &SelectionColorsStateHandle,
    cx: &mut Context<T>,
) -> gpui::Stateful<Div> {
    let live = model.interaction == InteractionLock::Live;
    let draft = state.borrow().draft.clone().filter(|d| d.row == index);

    let swatch_targets = row.targets.clone();
    let swatch = div()
        .id(SharedString::from(format!(
            "selection-color-{index}-swatch"
        )))
        .w(px(16.0))
        .h(px(16.0))
        .flex_none()
        .rounded_sm()
        .bg(swatch(&row.paint))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .on_click(cx.listener(move |host, _, _, cx| {
            if live {
                return;
            }
            host.run_selection_colors_action(
                SelectionColorsAction::OpenColorPicker {
                    targets: swatch_targets.clone(),
                },
                cx,
            );
        }));

    let value: AnyElement = match draft.as_ref().filter(|d| d.field == ColorRowField::Hex) {
        Some(open) => {
            let (typed, entered, escaped) = (Rc::clone(state), Rc::clone(state), Rc::clone(state));
            let model = model.clone();
            div()
                .flex_1()
                .child(
                    ui::text_field(
                        "selection-color-value",
                        open.text.text(),
                        "",
                        move |_: &mut T, text, cx| {
                            if let Some(draft) = typed.borrow_mut().draft.as_mut() {
                                draft.text.set_text(text);
                            }
                            cx.notify();
                        },
                        cx,
                    )
                    .on_enter(move |host: &mut T, cx| {
                        let action = entered.borrow_mut().handle_key("enter", &model);
                        if let Some(action) = action {
                            host.run_selection_colors_action(action, cx);
                        }
                        cx.notify();
                    })
                    .on_escape(move |_: &mut T, cx| {
                        escaped.borrow_mut().cancel();
                        cx.notify();
                    })
                    .autofocus(),
                )
                .into_any_element()
        }
        None => {
            let value_targets = row.targets.clone();
            let value_state = Rc::clone(state);
            let value_text = row.label();
            let linked = row.linked_name().is_some();
            field("selection-color-value", value_text.clone(), live)
                .flex_1()
                .on_click(cx.listener(move |host, _, _, cx| {
                    if live {
                        return;
                    }
                    if linked {
                        host.run_selection_colors_action(
                            SelectionColorsAction::OpenStylePicker {
                                targets: value_targets.clone(),
                            },
                            cx,
                        );
                    } else {
                        value_state.borrow_mut().begin_draft(
                            index,
                            ColorRowField::Hex,
                            value_text.clone(),
                        );
                        cx.notify();
                    }
                }))
                .into_any_element()
        }
    };

    let opacity: AnyElement = match draft.as_ref().filter(|d| d.field == ColorRowField::Opacity) {
        Some(open) => {
            let (typed, entered, escaped) = (Rc::clone(state), Rc::clone(state), Rc::clone(state));
            let model = model.clone();
            div()
                .w(px(48.0))
                .child(
                    ui::text_field(
                        "selection-color-opacity",
                        open.text.text(),
                        "",
                        move |_: &mut T, text, cx| {
                            if let Some(draft) = typed.borrow_mut().draft.as_mut() {
                                draft.text.set_text(text);
                            }
                            cx.notify();
                        },
                        cx,
                    )
                    .on_enter(move |host: &mut T, cx| {
                        let action = entered.borrow_mut().handle_key("enter", &model);
                        if let Some(action) = action {
                            host.run_selection_colors_action(action, cx);
                        }
                        cx.notify();
                    })
                    .on_escape(move |_: &mut T, cx| {
                        escaped.borrow_mut().cancel();
                        cx.notify();
                    })
                    .autofocus(),
                )
                .into_any_element()
        }
        None => {
            let opacity_state = Rc::clone(state);
            let opacity_value = percent_text(row.opacity_percent());
            field("selection-color-opacity", opacity_value.clone(), live)
                .w(px(48.0))
                .on_click(cx.listener(move |host, _, _, cx| {
                    if live {
                        return;
                    }
                    let _ = host;
                    opacity_state.borrow_mut().begin_draft(
                        index,
                        ColorRowField::Opacity,
                        opacity_value.clone(),
                    );
                    cx.notify();
                }))
                .into_any_element()
        }
    };

    let style_targets = row.targets.clone();
    let styles = button("selection-color-styles", "Style", live).on_click(cx.listener(
        move |host, _, _, cx| {
            if live {
                return;
            }
            host.run_selection_colors_action(
                SelectionColorsAction::OpenStylePicker {
                    targets: style_targets.clone(),
                },
                cx,
            );
        },
    ));

    let select_targets = row.targets.clone();
    let select = button("selection-color-select", "Select", live).on_click(cx.listener(
        move |host, _, _, cx| {
            if live {
                return;
            }
            host.run_selection_colors_action(
                SelectionColorsAction::SelectColor {
                    targets: select_targets.clone(),
                },
                cx,
            );
        },
    ));

    let mut out = div()
        .id(SharedString::from(format!("selection-color-{index}")))
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .gap_1()
        .child(swatch)
        .child(value)
        .child(opacity)
        .child(styles);
    if row.linked_name().is_some() {
        let detach_targets = row.targets.clone();
        out = out.child(
            button("selection-color-detach", row.detach_label(), live).on_click(cx.listener(
                move |host, _, _, cx| {
                    if live {
                        return;
                    }
                    host.run_selection_colors_action(
                        SelectionColorsAction::DetachColor {
                            targets: detach_targets.clone(),
                        },
                        cx,
                    );
                },
            )),
        );
    }
    out.child(select)
}

/// The Selection colors section, as an element.
///
/// Empty when the model has nothing worth a section ([`shows`]): the host can
/// mount it unconditionally.
pub fn section<T: SelectionColorsHost>(
    model: &SelectionColorsModel,
    state: &SelectionColorsStateHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    if !model.is_visible() {
        return div().into_any_element();
    }
    state.borrow_mut().observe(&model.ids);
    let rows = state.borrow_mut().rows_for(model);
    let all_open = state.borrow().is_all_open(&model.ids);
    let shown = if all_open {
        rows.len()
    } else {
        rows.len().min(FIRST_ROWS)
    };

    let mut list = div()
        .id("selection-colors-list")
        .flex()
        .flex_col()
        .gap(px(2.0))
        .max_h(px(MAX_ROWS_HEIGHT))
        .overflow_y_scroll();
    for (index, row) in rows.iter().take(shown).enumerate() {
        list = list.child(row_view(index, row, model, state, cx));
    }

    let mut column = div()
        .flex()
        .flex_col()
        .gap_2()
        .w_full()
        .px(px(14.0))
        .py(px(12.0))
        .child(
            div()
                .flex()
                .items_center()
                .h(px(28.0))
                .text_size(px(11.0))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(rgb(theme::tokens_now().text))
                .child("Selection colors"),
        )
        .child(list);
    if rows.len() > FIRST_ROWS && !all_open {
        let see_state = Rc::clone(state);
        let ids = model.ids.clone();
        let count = rows.len();
        column = column.child(
            div()
                .id("selection-colors-see-all")
                .h(px(22.0))
                .flex()
                .items_center()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
                .on_click(cx.listener(move |_host, _, _, cx| {
                    see_state.borrow_mut().open_all(&ids);
                    cx.notify();
                }))
                .child(SharedString::from(format!("See all {count} colors"))),
        );
    }
    column.into_any_element()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn test_paint(hex: &str) -> Paint {
        Paint::solid(Color::from_hex_or_name(hex).expect("a test colour parses"))
    }

    fn test_row(paint: Paint) -> SelectionColorRow {
        SelectionColorRow {
            paint,
            style: None,
            variable: None,
            style_name: None,
            variable_name: None,
            targets: Vec::new(),
        }
    }

    fn test_model(rows: Vec<SelectionColorRow>) -> SelectionColorsModel {
        SelectionColorsModel {
            ids: Vec::new(),
            rows,
            has_children: false,
            interaction: InteractionLock::Idle,
        }
    }

    #[test]
    fn a_section_needs_two_colours_or_a_container() {
        assert!(!shows(&[], false), "nothing to show");
        assert!(
            !shows(&[test_row(test_paint("#FF0000"))], false),
            "one colour, no children: a lone rectangle"
        );
        assert!(
            shows(&[test_row(test_paint("#FF0000"))], true),
            "a container's one colour still has children to explain"
        );
        assert!(shows(
            &[
                test_row(test_paint("#FF0000")),
                test_row(test_paint("#00FF00"))
            ],
            false
        ));
    }

    #[test]
    fn three_rows_are_listed_first() {
        let rows = (0..5).map(|_| test_row(test_paint("#FF0000"))).collect();
        assert_eq!(test_model(rows).first_rows().len(), FIRST_ROWS);
    }

    #[test]
    fn percentages_drop_a_trailing_zero() {
        assert_eq!(percent_text(100.0), "100%");
        assert_eq!(percent_text(70.0), "70%");
        assert_eq!(percent_text(99.9), "99.9%");
    }

    #[test]
    fn a_paint_is_named_the_way_the_engine_names_it() {
        assert_eq!(paint_name(&test_paint("#FF0000")), "FF0000");
        let mut half = test_paint("#FF0000");
        half.opacity = 0.5;
        assert_eq!(paint_name(&half), "FF0000 50%");
        assert_eq!(paint_name(&Paint::pattern(0)), "Pattern");
    }

    #[test]
    fn a_linked_row_shows_the_name_and_offers_detach() {
        let mut r = test_row(test_paint("#FF0000"));
        assert_eq!(r.label(), "FF0000");
        r.style = Some("s1".to_owned());
        r.style_name = Some("Brand".to_owned());
        assert_eq!(r.label(), "Brand", "the style's name, not its hex");
        assert_eq!(r.detach_label(), "Detach style");
        r.style = None;
        r.variable = Some("v1".to_owned());
        assert_eq!(r.detach_label(), "Detach variable");
    }

    #[test]
    fn a_typed_hex_keeps_its_alpha_as_opacity() {
        let red = test_paint("#FF0000");
        let green = paint_with_hex(&red, "00FF00").expect("a hex parses");
        assert_eq!(green.solid_color().expect("solid").to_hex(), "00FF00");
        assert_eq!(
            green.opacity, red.opacity,
            "no alpha in the text, no change"
        );

        let half = paint_with_hex(&red, "#FF000080").expect("a hex with alpha parses");
        assert_eq!(half.solid_color().expect("solid").to_hex(), "FF0000");
        assert!(
            (half.opacity - 0.5).abs() < 0.01,
            "alpha moved into opacity"
        );
        assert_eq!(paint_with_hex(&red, "not a colour"), None);
    }

    #[test]
    fn a_typed_opacity_is_clamped() {
        let red = test_paint("#FF0000");
        assert_eq!(paint_with_opacity(&red, 42.0).opacity, 0.42);
        assert_eq!(paint_with_opacity(&red, 150.0).opacity, 1.0);
        assert_eq!(paint_with_opacity(&red, -5.0).opacity, 0.0);
    }

    #[test]
    fn the_actions_that_are_commands_carry_the_engines_spelling() {
        let paint = test_paint("#FF0000");
        let set = SelectionColorsAction::SetPaint {
            targets: Vec::new(),
            paint: paint.clone(),
        };
        let (id, params) = set.command().expect("an engine command");
        assert_eq!(id, "selection.setPaint");
        assert_eq!(params["paint"], json!(paint));
        assert_eq!(params["targets"], json!([]));

        let id = |action: SelectionColorsAction| action.command().map(|(id, _)| id);
        assert_eq!(
            id(SelectionColorsAction::DetachColor {
                targets: Vec::new()
            }),
            Some("selection.detachColor".to_owned())
        );
        assert_eq!(
            id(SelectionColorsAction::SelectColor {
                targets: Vec::new()
            }),
            Some("selection.selectColor".to_owned())
        );
        assert_eq!(
            id(SelectionColorsAction::OpenColorPicker {
                targets: Vec::new()
            }),
            None,
            "the host opens the picker"
        );
    }

    #[test]
    fn see_all_holds_only_for_the_selection_it_was_opened_for() {
        let mut state = SelectionColorsState::new();
        let ids = [NodeId(1), NodeId(2)];
        assert!(!state.is_all_open(&ids));
        state.open_all(&ids);
        assert!(state.is_all_open(&ids));
        state.observe(&ids);
        assert!(state.is_all_open(&ids), "the same selection keeps it open");
        state.observe(&[NodeId(3)]);
        assert!(!state.is_all_open(&ids), "another selection starts short");
    }

    #[test]
    fn rows_are_frozen_for_the_length_of_an_interaction() {
        let mut state = SelectionColorsState::new();
        let red = test_row(test_paint("#FF0000"));
        let mut idle = test_model(vec![red.clone()]);
        idle.ids = vec![NodeId(1)];
        assert_eq!(
            state.rows_for(&idle),
            vec![red.clone()],
            "idle reads the document and fills the cache"
        );

        let mut live = idle.clone();
        live.interaction = InteractionLock::Live;
        live.rows = vec![test_row(test_paint("#00FF00"))];
        assert_eq!(
            state.rows_for(&live),
            vec![red],
            "a live gesture keeps the rows it started with"
        );

        let mut other = live;
        other.ids = vec![NodeId(2)];
        assert!(
            state.rows_for(&other).is_empty(),
            "another selection has no frozen rows"
        );
    }

    #[test]
    fn enter_commits_a_typed_hex_as_one_paint_change() {
        let m = test_model(vec![test_row(test_paint("#FF0000"))]);
        let mut state = SelectionColorsState::new();
        state.begin_draft(0, ColorRowField::Hex, "00FF00".to_owned());
        assert_eq!(
            state.handle_key("enter", &m),
            Some(SelectionColorsAction::SetPaint {
                targets: Vec::new(),
                paint: test_paint("#00FF00"),
            })
        );
        assert!(!state.is_busy(), "the field closed");
    }

    #[test]
    fn enter_commits_a_typed_opacity() {
        let m = test_model(vec![test_row(test_paint("#FF0000"))]);
        let mut state = SelectionColorsState::new();
        state.begin_draft(0, ColorRowField::Opacity, "50".to_owned());
        match state.handle_key("enter", &m).expect("a paint change") {
            SelectionColorsAction::SetPaint { paint, .. } => {
                assert_eq!(paint.opacity, 0.5);
            }
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn escape_gives_the_field_up() {
        let m = test_model(vec![test_row(test_paint("#FF0000"))]);
        let mut state = SelectionColorsState::new();
        state.begin_draft(0, ColorRowField::Hex, "00FF00".to_owned());
        assert_eq!(state.handle_key("escape", &m), None);
        assert!(!state.is_busy());
        assert_eq!(
            state.handle_key("enter", &m),
            None,
            "nothing open, nothing to commit"
        );
    }
}
