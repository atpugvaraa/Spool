//! Typography spacing: the spacing rows of the Typography panel.
//!
//! Ported from figcraft's `ui-egui/src/panels/typography/spacing.rs`. The
//! reference draws the line height, the letter spacing and the paragraph and
//! list spaces as one field each; this module owns the spacing model behind
//! them and their GPUI drawing.
//!
//! # What this module owns
//!
//! - [`SpacingId`]: one spacing property each, with the engine's property key,
//!   the panel's label, and the bounds the engine clamps to.
//! - [`line_height_unit`] and [`letter_spacing_unit`]: the unit a folded value
//!   is read in, so a bare number typed into a field keeps it.
//! - [`spacing_prop`] and [`spacing_command`]: the engine's property spelling
//!   and the command a typed value runs.
//! - [`draft_key`]: one keystroke against the panel's open spacing draft,
//!   committed through the field's grammar.
//! - [`spacing`]: the rows, drawn in the Typography panel's field style.
//!
//! # What is not here
//!
//! The field grammar is [`super::panel_typography`]'s: a spacing field is one
//! of its [`FieldId`]s, so `150%` means the same thing in a row and in a typed
//! draft. The font, alignment, decoration and path rows are not spacing and
//! stay in [`super::typography_fields`].
//!
//! # Reuse
//!
//! [`Fold`] is the Inspector's three-state fold and [`TextDraft`] is its text
//! buffer grammar; neither is copied here.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{LetterSpacing, LineHeight};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, Div, IntoElement, SharedString};
use serde_json::Value as JsonValue;

use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;
use crate::theme;

use super::panel_typography::{
    typography_command, SpacingUnit, TypographyAction, TypographyDraft, TypographyEdit,
    TypographyField, TypographyHost, TypographyModel, TypographyPanelState, TypographyTarget,
};
use super::typography_fields::{Field, FieldId, FieldSpec, FieldUnit};

// ═══════════════════════════════════════════════════════════════════════════
// The spacing model
// ═══════════════════════════════════════════════════════════════════════════

/// Which spacing property a row edits.
///
/// One variant per spacing row the reference draws: the line height and the
/// letter spacing of the font block, the paragraph spacing and indent, and the
/// space between list items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpacingId {
    /// The line height: automatic, pixels or a percentage.
    LineHeight,
    /// The letter spacing: pixels or a percentage.
    LetterSpacing,
    /// The space between paragraphs.
    ParagraphSpacing,
    /// The indent of paragraphs.
    ParagraphIndent,
    /// The space between the items of a list.
    ListSpacing,
}

impl SpacingId {
    /// Every spacing field, in the order the panel draws them.
    pub const ALL: [Self; 5] = [
        Self::LineHeight,
        Self::LetterSpacing,
        Self::ParagraphSpacing,
        Self::ParagraphIndent,
        Self::ListSpacing,
    ];

    /// The general typography field this spacing property reads through.
    pub fn field(self) -> FieldId {
        match self {
            Self::LineHeight => FieldId::LineHeight,
            Self::LetterSpacing => FieldId::LetterSpacing,
            Self::ParagraphSpacing => FieldId::ParagraphSpacing,
            Self::ParagraphIndent => FieldId::ParagraphIndent,
            Self::ListSpacing => FieldId::ListSpacing,
        }
    }

    /// The spacing field a panel draft belongs to, when it is one.
    pub fn of_draft(field: &TypographyField) -> Option<Self> {
        Some(match field {
            TypographyField::LineHeight => Self::LineHeight,
            TypographyField::LetterSpacing => Self::LetterSpacing,
            TypographyField::ParagraphSpacing => Self::ParagraphSpacing,
            TypographyField::ParagraphIndent => Self::ParagraphIndent,
            TypographyField::ListSpacing => Self::ListSpacing,
            _ => return None,
        })
    }

    /// The engine's property key, as `node.set` takes it.
    pub fn property(self) -> &'static str {
        match self {
            Self::LineHeight => "lineHeight",
            Self::LetterSpacing => "letterSpacing",
            Self::ParagraphSpacing => "paragraphSpacing",
            Self::ParagraphIndent => "paragraphIndent",
            Self::ListSpacing => "listSpacing",
        }
    }

    /// A stable name for element ids and tests.
    pub fn key(self) -> &'static str {
        self.field().key()
    }

    /// The panel's label for the field.
    pub fn label(self) -> &'static str {
        self.field().spec().label
    }

    /// The bounds and step the engine takes for the property.
    pub fn spec(self) -> FieldSpec {
        self.field().spec()
    }

    /// The unit the selection's value is in, when it agrees on one.
    pub fn unit(self, model: &TypographyModel) -> Option<SpacingUnit> {
        match self {
            Self::LineHeight => line_height_unit(&model.line_height),
            Self::LetterSpacing => letter_spacing_unit(&model.letter_spacing),
            Self::ParagraphSpacing | Self::ParagraphIndent | Self::ListSpacing => None,
        }
    }

    /// Read the property out of the panel's model.
    pub fn read(self, model: &TypographyModel) -> Field {
        self.field().read(model)
    }

    /// The typed text as the engine's edit.
    ///
    /// A bare number keeps the unit the current value is in, exactly as the
    /// reference's spacing fields do.
    pub fn parse(self, unit: Option<SpacingUnit>, typed: &str) -> Option<TypographyEdit> {
        self.field()
            .parse(unit.map(FieldUnit::of_spacing), typed)
    }

    /// The panel's draft for this field, its text selected.
    pub fn draft(
        self,
        model: &TypographyModel,
        target: &TypographyTarget,
    ) -> Option<TypographyDraft> {
        self.field().read(model).draft(target)
    }
}

/// The unit a folded line height is read in.
///
/// A percentage stays a percentage and pixels stay pixels; the automatic value
/// has no number, and a disagreement has no unit, so no field shows a unit the
/// user never chose.
pub fn line_height_unit(value: &Fold<LineHeight>) -> Option<SpacingUnit> {
    match value {
        Fold::One(LineHeight::Percent(_)) => Some(SpacingUnit::Percent),
        Fold::One(LineHeight::Pixels(_)) => Some(SpacingUnit::Pixels),
        Fold::One(LineHeight::Auto) => Some(SpacingUnit::Auto),
        Fold::Mixed | Fold::Unset => None,
    }
}

/// The unit a folded letter spacing is read in.
///
/// Pixels stay pixels and a percentage stays a percentage; a disagreement has
/// no unit.
pub fn letter_spacing_unit(value: &Fold<LetterSpacing>) -> Option<SpacingUnit> {
    match value {
        Fold::One(LetterSpacing::Pixels(_)) => Some(SpacingUnit::Pixels),
        Fold::One(LetterSpacing::Percent(_)) => Some(SpacingUnit::Percent),
        Fold::Mixed | Fold::Unset => None,
    }
}

/// The engine's property and value for a typed spacing value.
pub fn spacing_prop(
    id: SpacingId,
    unit: Option<SpacingUnit>,
    typed: &str,
) -> Option<(&'static str, JsonValue)> {
    id.parse(unit, typed)?.prop()
}

/// The engine's command and its parameters for a typed spacing value.
pub fn spacing_command(
    id: SpacingId,
    unit: Option<SpacingUnit>,
    typed: &str,
    target: &TypographyTarget,
) -> Option<(String, JsonValue)> {
    Some(typography_command(&id.parse(unit, typed)?, target))
}

/// One keystroke against the panel's open spacing draft.
///
/// [`TextDraft`]'s grammar edits the buffer; Enter commits it through the
/// field's own grammar and bounds, Escape gives it up, and every other key is
/// the buffer's. A draft that belongs to another part of the panel is left
/// untouched. Returns the change Enter asked for, if any.
pub fn draft_key(state: &mut TypographyPanelState, key: &str) -> Option<TypographyAction> {
    let id = SpacingId::of_draft(&state.draft.as_ref()?.field)?;
    let draft = state.draft.as_mut()?;
    match TextDraft::edit(&mut draft.text, &mut draft.select_all, key) {
        KeyOutcome::Commit => {
            let draft = state.draft.take()?;
            Some(TypographyAction::Edit {
                edit: id.parse(draft.unit, &draft.text)?,
                target: draft.target,
            })
        }
        KeyOutcome::Cancel => {
            state.draft.take();
            None
        }
        KeyOutcome::Consumed | KeyOutcome::Ignored => None,
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The drawing
// ═══════════════════════════════════════════════════════════════════════════

/// The spacing rows of the Typography section.
///
/// The line height with the letter spacing, the paragraph spacing with the
/// indent, and the list spacing, in the reference's order. Each field is drawn
/// in the panel's field style: its label above a box holding the value, its
/// unit and its step buttons.
pub const ROWS: &[&[SpacingId]] = &[
    &[SpacingId::LineHeight, SpacingId::LetterSpacing],
    &[SpacingId::ParagraphSpacing, SpacingId::ParagraphIndent],
    &[SpacingId::ListSpacing],
];

/// The spacing rows of the Typography section, as an element.
pub fn spacing<T: TypographyHost>(
    model: &TypographyModel,
    state: &Rc<RefCell<TypographyPanelState>>,
    cx: &mut Context<T>,
) -> Div {
    let mut column = div().flex().flex_col().gap_2();
    for row in ROWS {
        column = column.child(spacing_row(row, model, state, cx));
    }
    column
}

/// One row of spacing fields.
fn spacing_row<T: TypographyHost>(
    ids: &[SpacingId],
    model: &TypographyModel,
    state: &Rc<RefCell<TypographyPanelState>>,
    cx: &mut Context<T>,
) -> Div {
    let mut row = div().flex().flex_row().gap_2().items_start();
    for id in ids {
        row = row.child(spacing_column(*id, model, state, cx));
    }
    row
}

/// One spacing field: its label and its box.
fn spacing_column<T: TypographyHost>(
    id: SpacingId,
    model: &TypographyModel,
    state: &Rc<RefCell<TypographyPanelState>>,
    cx: &mut Context<T>,
) -> Div {
    let field = id.read(model);
    div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_1()
        .child(spacing_label(id))
        .child(spacing_box(id, &field, model, state, cx))
}

/// The field's label, in the panel's small secondary text.
fn spacing_label(id: SpacingId) -> Div {
    div()
        .text_size(px(10.0))
        .text_color(rgb(theme::TEXT_SECONDARY))
        .child(SharedString::from(id.label()))
}

/// The field's box: the value, its suffix, and the step buttons.
///
/// Clicking the value opens the panel's draft with the text selected, exactly
/// as the numeric field rows do.
fn spacing_box<T: TypographyHost>(
    id: SpacingId,
    field: &Field,
    model: &TypographyModel,
    state: &Rc<RefCell<TypographyPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let draft_text = {
        let state = state.borrow();
        state
            .draft
            .as_ref()
            .filter(|draft| SpacingId::of_draft(&draft.field) == Some(id))
            .map(|draft| draft.text.clone())
    };
    let active = draft_text.is_some();
    let shown = draft_text.unwrap_or_else(|| field.text());

    let field_box = div()
        .id(id.key())
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_1()
        .h(px(24.0))
        .px(px(6.0))
        .rounded_md()
        .border_1()
        .border_color(rgb(if active { theme::ACCENT } else { theme::BORDER }))
        .bg(rgb(if active {
            theme::ACCENT_WASH
        } else {
            theme::SURFACE
        }))
        .text_size(px(11.0))
        .text_color(rgb(theme::TEXT))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_1()
                .flex_1()
                .child(SharedString::from(shown))
                .child(
                    div()
                        .text_color(rgb(theme::TEXT_MUTED))
                        .child(SharedString::from(field.suffix())),
                ),
        )
        .child(stepper(id, field, -1, "−", model, cx))
        .child(stepper(id, field, 1, "+", model, cx));

    let field = field.clone();
    let target = model.target();
    let state = state.clone();
    field_box
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
        .on_click(cx.listener(move |_this, _event, _window, cx| {
            if let Some(draft) = field.draft(&target) {
                state.borrow_mut().draft = Some(draft);
                cx.notify();
            }
        }))
        .into_any_element()
}

/// One step button: the field's value moved by one step, clamped.
fn stepper<T: TypographyHost>(
    id: SpacingId,
    field: &Field,
    delta: i32,
    glyph: &'static str,
    model: &TypographyModel,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let field = field.clone();
    let target = model.target();
    let element_id = SharedString::from(format!("ty-spacing-step-{}-{delta}", id.key()));
    div()
        .id(element_id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(14.0))
        .h(px(14.0))
        .rounded_md()
        .text_color(rgb(theme::TEXT_MUTED))
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(rgb(theme::SURFACE_HOVER))
                .text_color(rgb(theme::TEXT))
        })
        .child(glyph)
        .on_click(cx.listener(move |this, _event, _window, cx| {
            if let Some(action) = field.stepped(delta, &target) {
                this.run_typography_action(action, cx);
            }
        }))
}
