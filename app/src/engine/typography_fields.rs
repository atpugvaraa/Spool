//! Typography fields: the per-property number fields of the Typography panel.
//!
//! Ported from figcraft's `ui-egui/src/panels/typography/fields.rs`. The
//! reference draws the font rows and the paragraph rows as a grid of fields;
//! this module owns the field model behind them and the GPUI drawing of the
//! numeric ones.
//!
//! # What this module owns
//!
//! - [`FieldId`]: one numeric typography property each, with the panel's label,
//!   the unit it is read in, and the bounds the engine clamps to.
//! - [`Field`]: that property read out of a [`TypographyModel`] as one of the
//!   three states [`Fold`] knows - a value, a disagreement, an absence - plus
//!   the unit the value is in and the suffix the engine expects.
//! - [`Field::parse`]: the field's grammar, handing back the same
//!   [`TypographyEdit`] the panel commits, so a typed value and a stepped one
//!   are one edit.
//! - [`draft_key`]: one keystroke against the panel's open draft, committed
//!   through the field's grammar and bounds.
//! - [`fields`]: the rows, drawn in the Typography panel's field style.
//!
//! # What is not here
//!
//! The reference's family and style pickers, its segmented controls, its
//! checkboxes, its colour field and its font-feature list are the panel's, not
//! the fields': [`super::panel_typography`] draws them, and they are not
//! duplicated here. The numeric fields are the ones this slice ports.
//!
//! # Reuse
//!
//! [`Fold`] is the Inspector's three-state fold and [`TextDraft`] is its text
//! buffer grammar; neither is copied here. The engine's spellings and parsers
//! are [`super::panel_typography`]'s, so a field and a panel row can never
//! disagree about what `150%` means.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{LetterSpacing, LineHeight, TextAlignH, TextAutoResize, TextDecoration};
use gpui::{div, prelude::*, px, rgb, AnyElement, Context, Div, IntoElement, SharedString};
use serde_json::Value as JsonValue;

use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;
use crate::theme;

use super::panel_typography::{
    parse_decoration_length, parse_letter_spacing, parse_line_height, typography_command,
    SpacingUnit, TypographyAction, TypographyDraft, TypographyEdit, TypographyField,
    TypographyHost, TypographyModel, TypographyPanelState, TypographyTarget, AUTO, MIXED, NOT_SET,
    NO_INDENT,
};
use super::ui;

// ═══════════════════════════════════════════════════════════════════════════
// The field model
// ═══════════════════════════════════════════════════════════════════════════

/// Which numeric typography property a field edits.
///
/// One variant per row the reference's fields file draws as a number field:
/// the font size, the line height, the letter spacing, the paragraph spacing,
/// the paragraph indent, the list spacing, the decoration's thickness and
/// offset, the line limit and where text starts along a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldId {
    /// The font size, in points.
    FontSize,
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
    /// How wide a decoration is.
    DecorationThickness,
    /// Where a decoration sits.
    DecorationOffset,
    /// The number of lines the text is cut to.
    MaxLines,
    /// Where the text starts along a path, read as a percentage.
    PathStart,
}

impl FieldId {
    /// Every field, in the order the panel draws them.
    pub const ALL: [Self; 10] = [
        Self::FontSize,
        Self::LineHeight,
        Self::LetterSpacing,
        Self::ParagraphSpacing,
        Self::ParagraphIndent,
        Self::ListSpacing,
        Self::DecorationThickness,
        Self::DecorationOffset,
        Self::MaxLines,
        Self::PathStart,
    ];

    /// The field the panel's draft belongs to.
    ///
    /// The draft is the panel's, so it knows only the fields it can type into;
    /// the font size is stepped here instead and has no draft.
    pub fn of_draft(field: &TypographyField) -> Self {
        match field {
            TypographyField::LineHeight => Self::LineHeight,
            TypographyField::LetterSpacing => Self::LetterSpacing,
            TypographyField::ParagraphSpacing => Self::ParagraphSpacing,
            TypographyField::ParagraphIndent => Self::ParagraphIndent,
            TypographyField::ListSpacing => Self::ListSpacing,
            TypographyField::DecorationThickness => Self::DecorationThickness,
            TypographyField::DecorationOffset => Self::DecorationOffset,
            TypographyField::MaxLines => Self::MaxLines,
            TypographyField::PathStart => Self::PathStart,
        }
    }

    /// The panel's draft field for this field, when it has one.
    pub fn draft_field(self) -> Option<TypographyField> {
        Some(match self {
            Self::FontSize => return None,
            Self::LineHeight => TypographyField::LineHeight,
            Self::LetterSpacing => TypographyField::LetterSpacing,
            Self::ParagraphSpacing => TypographyField::ParagraphSpacing,
            Self::ParagraphIndent => TypographyField::ParagraphIndent,
            Self::ListSpacing => TypographyField::ListSpacing,
            Self::DecorationThickness => TypographyField::DecorationThickness,
            Self::DecorationOffset => TypographyField::DecorationOffset,
            Self::MaxLines => TypographyField::MaxLines,
            Self::PathStart => TypographyField::PathStart,
        })
    }

    /// A stable name for this field, for element ids and tests.
    pub fn key(self) -> &'static str {
        match self {
            Self::FontSize => "ty-font-size",
            Self::LineHeight => "ty-line-height",
            Self::LetterSpacing => "ty-letter-spacing",
            Self::ParagraphSpacing => "ty-paragraph-spacing",
            Self::ParagraphIndent => "ty-paragraph-indent",
            Self::ListSpacing => "ty-list-spacing",
            Self::DecorationThickness => "ty-decoration-thickness",
            Self::DecorationOffset => "ty-decoration-offset",
            Self::MaxLines => "ty-max-lines",
            Self::PathStart => "ty-path-start",
        }
    }

    /// The field's bounds and step.
    ///
    /// The bounds are the ones the reference clamps to at commit (the engine
    /// clamps a font size to 1..5000 itself, and a list spacing to 0..10000);
    /// an infinite bound is a property the engine does not bound.
    pub fn spec(self) -> FieldSpec {
        let (label, min, max, step) = match self {
            Self::FontSize => ("Font size", 1.0, 5000.0, 1.0),
            Self::LineHeight => ("Line height", 0.0, f64::INFINITY, 1.0),
            Self::LetterSpacing => ("Letter spacing", f64::NEG_INFINITY, f64::INFINITY, 1.0),
            Self::ParagraphSpacing => ("Paragraph spacing", 0.0, 10_000.0, 1.0),
            Self::ParagraphIndent => ("Paragraph indent", 0.0, 10_000.0, 1.0),
            Self::ListSpacing => ("List spacing", 0.0, 10_000.0, 1.0),
            Self::DecorationThickness => ("Thickness", -1000.0, 1000.0, 0.5),
            Self::DecorationOffset => ("Offset", -1000.0, 1000.0, 0.5),
            Self::MaxLines => ("Max lines", 0.0, 10_000.0, 1.0),
            Self::PathStart => ("Start", 0.0, 100.0, 1.0),
        };
        FieldSpec {
            id: self,
            label,
            min,
            max,
            step,
        }
    }

    /// Read this field out of the panel's model.
    pub fn read(self, model: &TypographyModel) -> Field {
        let (reading, unit) = match self {
            Self::FontSize => number_fold(model.font_size),
            Self::LineHeight => line_height_fold(model.line_height),
            Self::LetterSpacing => letter_spacing_fold(model.letter_spacing),
            Self::ParagraphSpacing => number_fold(model.paragraph_spacing),
            Self::ParagraphIndent => number_fold(model.paragraph_indent),
            Self::ListSpacing => number_fold(model.list_spacing),
            Self::DecorationThickness => line_height_fold(model.decoration_thickness),
            Self::DecorationOffset => line_height_fold(model.decoration_offset),
            Self::MaxLines => number_fold(model.max_lines.map(f64::from)),
            // The engine keeps where the text starts as a fraction of the
            // path; the field shows it as the percentage the reference does.
            Self::PathStart => match model.path_start {
                Fold::One(start) => (FieldReading::Value(start * 100.0), Some(FieldUnit::Percent)),
                Fold::Mixed => (FieldReading::Mixed, Some(FieldUnit::Percent)),
                Fold::Unset => (FieldReading::Unset, Some(FieldUnit::Percent)),
            },
        };
        Field {
            id: self,
            spec: self.spec(),
            reading,
            unit,
        }
    }

    /// The typed text as the engine's edit, if the engine would accept it.
    ///
    /// `unit` is the unit the field's current value is in: a bare number keeps
    /// it, exactly as the reference's spacing fields do.
    pub fn parse(self, unit: Option<FieldUnit>, typed: &str) -> Option<TypographyEdit> {
        let spec = self.spec();
        let spacing = unit.and_then(FieldUnit::spacing);
        Some(match self {
            Self::FontSize => TypographyEdit::FontSize(spec.clamp(parse_number(typed)?)),
            Self::LineHeight => TypographyEdit::LineHeight(clamp_line_height(
                parse_line_height(typed, spacing)?,
                spec,
            )),
            Self::LetterSpacing => {
                TypographyEdit::LetterSpacing(parse_letter_spacing(typed, spacing)?)
            }
            Self::ParagraphSpacing => {
                TypographyEdit::ParagraphSpacing(spec.clamp(parse_number(typed)?))
            }
            Self::ParagraphIndent => {
                TypographyEdit::ParagraphIndent(spec.clamp(parse_number(typed)?))
            }
            Self::ListSpacing => TypographyEdit::ListSpacing(spec.clamp(parse_number(typed)?)),
            Self::DecorationThickness => TypographyEdit::TextDecorationThickness(
                clamp_line_height(parse_decoration_length(typed)?, spec),
            ),
            Self::DecorationOffset => TypographyEdit::TextDecorationOffset(clamp_line_height(
                parse_decoration_length(typed)?,
                spec,
            )),
            Self::MaxLines => {
                let lines = parse_number(typed)?;
                if lines < 0.0 {
                    return None;
                }
                TypographyEdit::MaxLines((lines.round() as u32).min(spec.max as u32))
            }
            Self::PathStart => {
                let percent = parse_number(typed)?;
                if !(0.0..=100.0).contains(&percent) {
                    return None;
                }
                TypographyEdit::PathStart(percent / 100.0)
            }
        })
    }

    /// The edit a stepped value makes.
    ///
    /// The unit is kept when it is known, so stepping a percentage line height
    /// stays a percentage; a field with no unit steps in pixels.
    fn edit_from_value(self, unit: Option<FieldUnit>, value: f64) -> TypographyEdit {
        match self {
            Self::FontSize => TypographyEdit::FontSize(value),
            Self::LineHeight => TypographyEdit::LineHeight(line_height_of(unit, value)),
            Self::LetterSpacing => TypographyEdit::LetterSpacing(letter_spacing_of(unit, value)),
            Self::ParagraphSpacing => TypographyEdit::ParagraphSpacing(value),
            Self::ParagraphIndent => TypographyEdit::ParagraphIndent(value),
            Self::ListSpacing => TypographyEdit::ListSpacing(value),
            Self::DecorationThickness => {
                TypographyEdit::TextDecorationThickness(line_height_of(unit, value))
            }
            Self::DecorationOffset => {
                TypographyEdit::TextDecorationOffset(line_height_of(unit, value))
            }
            Self::MaxLines => TypographyEdit::MaxLines(value.round() as u32),
            Self::PathStart => TypographyEdit::PathStart(value / 100.0),
        }
    }
}

/// The bounds and the step of one field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldSpec {
    /// The field these bounds belong to.
    pub id: FieldId,
    /// The panel's label for the field.
    pub label: &'static str,
    /// The smallest value the engine takes.
    pub min: f64,
    /// The largest value the engine takes; infinity when it has no bound.
    pub max: f64,
    /// How much one step changes the value.
    pub step: f64,
}

impl FieldSpec {
    /// The value inside the field's bounds.
    pub fn clamp(self, value: f64) -> f64 {
        value.clamp(self.min, self.max)
    }
}

/// The unit a field's value is in.
///
/// The engine's units, plus the automatic value a line height or a decoration
/// length can have: a percentage of the font size, pixels, auto, or a plain
/// count (a line limit, where the text starts along a path read as a
/// percentage).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldUnit {
    /// A plain number: a line count.
    Number,
    /// A number of pixels.
    Pixels,
    /// A percentage of the font size.
    Percent,
    /// The engine's automatic value.
    Auto,
}

impl FieldUnit {
    /// The suffix the engine wants after the number.
    ///
    /// A percentage is written with its sign, because a bare number would be
    /// read as pixels; pixels are written bare, which the engine reads as
    /// pixels; a count has no suffix.
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Percent => "%",
            Self::Pixels | Self::Auto | Self::Number => "",
        }
    }

    /// The draft's unit, when the field is typed into.
    pub fn spacing(self) -> Option<SpacingUnit> {
        match self {
            Self::Pixels => Some(SpacingUnit::Pixels),
            Self::Percent => Some(SpacingUnit::Percent),
            Self::Auto => Some(SpacingUnit::Auto),
            Self::Number => None,
        }
    }

    /// The field unit of a draft's unit.
    pub fn of_spacing(unit: SpacingUnit) -> Self {
        match unit {
            SpacingUnit::Pixels => Self::Pixels,
            SpacingUnit::Percent => Self::Percent,
            SpacingUnit::Auto => Self::Auto,
        }
    }
}

/// What one field reads as across the selection.
///
/// The same three states as [`Fold`], flattened to a number: a disagreement
/// carries no value, so no row can show one the user never chose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FieldReading {
    /// Every reading agrees on this value.
    Value(f64),
    /// The readings disagree.
    Mixed,
    /// Every reading agrees the property is not set.
    Unset,
}

/// One typography property, read and ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    /// Which property this is.
    pub id: FieldId,
    /// Its label, bounds and step.
    pub spec: FieldSpec,
    /// What the selection reads as.
    pub reading: FieldReading,
    /// The unit the value is in, when the selection agrees on one.
    pub unit: Option<FieldUnit>,
}

impl Field {
    /// Read one field out of the panel's model.
    pub fn read(id: FieldId, model: &TypographyModel) -> Self {
        id.read(model)
    }

    /// The field a draft is typing into.
    pub fn from_draft(draft: &TypographyDraft) -> Self {
        let id = FieldId::of_draft(&draft.field);
        Self {
            id,
            spec: id.spec(),
            reading: FieldReading::Unset,
            unit: draft.unit.map(FieldUnit::of_spacing),
        }
    }

    /// The number, or the word for a disagreement or an absence.
    pub fn text(&self) -> String {
        match self.reading {
            FieldReading::Value(value) => figcraft_doc::trim_num(value),
            FieldReading::Mixed => MIXED.to_owned(),
            FieldReading::Unset => match self.unit {
                Some(FieldUnit::Auto) => AUTO.to_owned(),
                _ => NOT_SET.to_owned(),
            },
        }
    }

    /// The suffix the engine wants after the number, when there is a number.
    pub fn suffix(&self) -> &'static str {
        match (self.reading, self.unit) {
            (FieldReading::Value(_), Some(unit)) => unit.suffix(),
            _ => "",
        }
    }

    /// The typed text as the engine's edit.
    pub fn parse(&self, typed: &str) -> Option<TypographyEdit> {
        self.id.parse(self.unit, typed)
    }

    /// The typed text as the change the panel runs.
    pub fn action(&self, typed: &str, target: &TypographyTarget) -> Option<TypographyAction> {
        Some(TypographyAction::Edit {
            edit: self.parse(typed)?,
            target: target.clone(),
        })
    }

    /// The typed text as the engine's command and its parameters.
    pub fn command(&self, typed: &str, target: &TypographyTarget) -> Option<(String, JsonValue)> {
        let TypographyAction::Edit { edit, target } = self.action(typed, target)?;
        Some(typography_command(&edit, &target))
    }

    /// The change one step up or down makes, from the value shown.
    ///
    /// A disagreement or an absence steps from zero, which is what the
    /// reference's scrub does; the spec clamps it, so a font size never leaves
    /// 1..5000 and a line limit never goes below zero.
    pub fn stepped(&self, steps: i32, target: &TypographyTarget) -> Option<TypographyAction> {
        let base = match self.reading {
            FieldReading::Value(value) => value,
            FieldReading::Mixed | FieldReading::Unset => 0.0,
        };
        let value = self.spec.clamp(base + self.spec.step * f64::from(steps));
        Some(TypographyAction::Edit {
            edit: self.id.edit_from_value(self.unit, value),
            target: target.clone(),
        })
    }

    /// The panel's draft for this field, text selected so the first keystroke
    /// replaces it.
    ///
    /// `None` for a field the panel's draft cannot hold (the font size), which
    /// is stepped instead.
    pub fn draft(&self, target: &TypographyTarget) -> Option<TypographyDraft> {
        Some(TypographyDraft {
            field: self.id.draft_field()?,
            text: self.text(),
            select_all: true,
            target: target.clone(),
            unit: self.unit.and_then(FieldUnit::spacing),
        })
    }
}

/// One keystroke against the panel's open draft.
///
/// [`TextDraft`]'s grammar edits the buffer; Enter commits it through the
/// field's own grammar and bounds, Escape gives it up, and every other key is
/// the buffer's. Returns the change Enter asked for, if any.
pub fn draft_key(state: &mut TypographyPanelState, key: &str) -> Option<TypographyAction> {
    let draft = state.draft.as_mut()?;
    match TextDraft::edit(&mut draft.text, &mut draft.select_all, key) {
        KeyOutcome::Commit => {
            let draft = state.draft.take()?;
            let field = Field::from_draft(&draft);
            Some(TypographyAction::Edit {
                edit: field.parse(&draft.text)?,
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

/// A number the user typed, if it is a finite one.
fn parse_number(text: &str) -> Option<f64> {
    let value: f64 = text.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

/// A line height inside the field's bounds; auto stays auto.
fn clamp_line_height(height: LineHeight, spec: FieldSpec) -> LineHeight {
    match height {
        LineHeight::Auto => LineHeight::Auto,
        LineHeight::Pixels(value) => LineHeight::Pixels(spec.clamp(value)),
        LineHeight::Percent(value) => LineHeight::Percent(spec.clamp(value)),
    }
}

/// A number as a line height in the field's unit.
fn line_height_of(unit: Option<FieldUnit>, value: f64) -> LineHeight {
    match unit {
        Some(FieldUnit::Percent) => LineHeight::Percent(value),
        _ => LineHeight::Pixels(value),
    }
}

/// A number as a letter spacing in the field's unit.
fn letter_spacing_of(unit: Option<FieldUnit>, value: f64) -> LetterSpacing {
    match unit {
        Some(FieldUnit::Pixels) => LetterSpacing::Pixels(value),
        _ => LetterSpacing::Percent(value),
    }
}

/// A fold of plain numbers.
fn number_fold(value: Fold<f64>) -> (FieldReading, Option<FieldUnit>) {
    match value {
        Fold::One(value) => (FieldReading::Value(value), Some(FieldUnit::Number)),
        Fold::Mixed => (FieldReading::Mixed, None),
        Fold::Unset => (FieldReading::Unset, None),
    }
}

/// A fold of line heights, with the unit the shown value is in.
fn line_height_fold(value: Fold<LineHeight>) -> (FieldReading, Option<FieldUnit>) {
    match value {
        Fold::One(LineHeight::Auto) => (FieldReading::Unset, Some(FieldUnit::Auto)),
        Fold::One(LineHeight::Pixels(px)) => (FieldReading::Value(px), Some(FieldUnit::Pixels)),
        Fold::One(LineHeight::Percent(percent)) => {
            (FieldReading::Value(percent), Some(FieldUnit::Percent))
        }
        Fold::Mixed => (FieldReading::Mixed, None),
        Fold::Unset => (FieldReading::Unset, None),
    }
}

/// A fold of letter spacings, with the unit the shown value is in.
fn letter_spacing_fold(value: Fold<LetterSpacing>) -> (FieldReading, Option<FieldUnit>) {
    match value {
        Fold::One(LetterSpacing::Pixels(px)) => (FieldReading::Value(px), Some(FieldUnit::Pixels)),
        Fold::One(LetterSpacing::Percent(percent)) => {
            (FieldReading::Value(percent), Some(FieldUnit::Percent))
        }
        Fold::Mixed => (FieldReading::Mixed, None),
        Fold::Unset => (FieldReading::Unset, None),
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The drawing
// ═══════════════════════════════════════════════════════════════════════════

/// The numeric field rows of the Typography section.
///
/// The rows the reference draws in its font and paragraph blocks, in its
/// order: the size, the line height with the letter spacing, the paragraph
/// spacing with the indent, the list spacing with the line limit, the
/// decoration's thickness and offset, and where text starts along a path. A
/// row whose property does not apply to the selection is not drawn, exactly as
/// the reference hides it.
pub fn fields<T: TypographyHost>(
    model: &TypographyModel,
    state: &Rc<RefCell<TypographyPanelState>>,
    cx: &mut Context<T>,
) -> Div {
    let mut column = div().flex().flex_col().gap_2();
    column = column.child(property_row(&[(FieldId::FontSize, None)], model, state, cx));
    column = column.child(property_row(
        &[(FieldId::LineHeight, None), (FieldId::LetterSpacing, None)],
        model,
        state,
        cx,
    ));
    column = column.child(property_row(
        &[
            (FieldId::ParagraphSpacing, None),
            (FieldId::ParagraphIndent, indent_reason(model)),
        ],
        model,
        state,
        cx,
    ));
    let mut list = vec![(FieldId::ListSpacing, None)];
    if truncating(model) {
        list.push((FieldId::MaxLines, None));
    }
    column = column.child(property_row(&list, model, state, cx));
    if let Some(decoration) = decoration_fields(model) {
        column = column.child(property_row(&decoration, model, state, cx));
    }
    if model.on_path.value() == Some(true) {
        column = column.child(property_row(
            &[(FieldId::PathStart, None)],
            model,
            state,
            cx,
        ));
    }
    column
}

/// Why a paragraph indent cannot be set on this text, if it cannot.
///
/// The indent hangs off the aligned edge, so a centred or justified line has
/// no edge to hang it from; the field stays visible but off, as it does in the
/// reference.
fn indent_reason(model: &TypographyModel) -> Option<&'static str> {
    match model.text_align.value() {
        Some(TextAlignH::Center | TextAlignH::Justified) => Some(NO_INDENT),
        _ => None,
    }
}

/// Whether the text is cut to a line limit, so the limit field applies.
fn truncating(model: &TypographyModel) -> bool {
    matches!(
        model.text_auto_resize.value(),
        Some(TextAutoResize::Truncate)
    )
}

/// The decoration fields that apply to the shown decoration.
fn decoration_fields(model: &TypographyModel) -> Option<Vec<(FieldId, Option<&'static str>)>> {
    match model.decoration.value()? {
        TextDecoration::Underline => Some(vec![
            (FieldId::DecorationThickness, None),
            (FieldId::DecorationOffset, None),
        ]),
        TextDecoration::Strikethrough => Some(vec![(FieldId::DecorationThickness, None)]),
        TextDecoration::None => None,
    }
}

/// One row of field columns.
fn property_row<T: TypographyHost>(
    fields: &[(FieldId, Option<&'static str>)],
    model: &TypographyModel,
    state: &Rc<RefCell<TypographyPanelState>>,
    cx: &mut Context<T>,
) -> Div {
    let mut row = div().flex().flex_row().gap_2().items_start();
    for (id, reason) in fields {
        row = row.child(field_column(*id, *reason, model, state, cx));
    }
    row
}

/// One field: its label, the field itself, and why it is off if it is.
fn field_column<T: TypographyHost>(
    id: FieldId,
    reason: Option<&'static str>,
    model: &TypographyModel,
    state: &Rc<RefCell<TypographyPanelState>>,
    cx: &mut Context<T>,
) -> Div {
    let field = Field::read(id, model);
    let mut column = div()
        .flex()
        .flex_col()
        .gap_1()
        .flex_1()
        .child(field_label(&field))
        .child(field_box(&field, reason, model, state, cx));
    if let Some(reason) = reason {
        column = column.child(
            div()
                .text_size(px(10.0))
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(SharedString::from(reason)),
        );
    }
    column
}

/// The field's label, in the panel's small secondary text.
fn field_label(field: &Field) -> Div {
    div()
        .text_size(px(10.0))
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(SharedString::from(field.spec.label))
}

/// The field's box: the value, its suffix, and the step buttons.
///
/// Clicking the value opens the panel's draft with the text selected; a field
/// with a reason is shown muted and opens nothing.
fn field_box<T: TypographyHost>(
    field: &Field,
    reason: Option<&'static str>,
    model: &TypographyModel,
    state: &Rc<RefCell<TypographyPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let draft_text = {
        let state = state.borrow();
        state
            .draft
            .as_ref()
            .filter(|draft| FieldId::of_draft(&draft.field) == field.id)
            .map(|draft| draft.text.clone())
    };
    // The open draft is the field: the panel's buffer is what is typed
    // into, through gpui-component's Input instead of a hand-routed div.
    if let Some(text) = draft_text {
        return draft_field(field.id, &text, state, cx);
    }
    let shown = field.text();
    let enabled = reason.is_none();

    let field_box = div()
        .id(field.id.key())
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap_1()
        .h(px(24.0))
        .px(px(6.0))
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .bg(rgb(theme::tokens_now().panel))
        .text_size(px(11.0))
        .text_color(rgb(if enabled {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_tertiary
        }))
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
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .child(SharedString::from(field.suffix())),
                ),
        )
        .child(stepper(field, -1, "−", model, cx))
        .child(stepper(field, 1, "+", model, cx));

    if !enabled {
        return field_box.into_any_element();
    }
    let field = field.clone();
    let target = model.target();
    let state = state.clone();
    field_box
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .on_click(cx.listener(move |_this, _event, _window, cx| {
            if let Some(draft) = field.draft(&target) {
                state.borrow_mut().draft = Some(draft);
                cx.notify();
            }
        }))
        .into_any_element()
}

/// The open draft, as gpui-component's Input.
///
/// The same selector the box used is the input's. Typing writes the panel's
/// buffer, Enter commits it through the section's Enter path, and Escape gives
/// it up.
fn draft_field<T: TypographyHost>(
    id: FieldId,
    text: &str,
    state: &Rc<RefCell<TypographyPanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let (typed, entered, escaped) = (Rc::clone(state), Rc::clone(state), Rc::clone(state));
    ui::text_field(
        id.key(),
        text,
        "",
        move |_: &mut T, text, cx| {
            if let Some(draft) = typed.borrow_mut().draft.as_mut() {
                draft.text = text.to_owned();
                draft.select_all = false;
            }
            cx.notify();
        },
        cx,
    )
    .on_enter(move |host: &mut T, cx| {
        let action = entered.borrow_mut().handle_key("enter");
        if let Some(action) = action {
            host.run_typography_action(action, cx);
        }
        cx.notify();
    })
    .on_escape(move |_: &mut T, cx| {
        escaped.borrow_mut().cancel();
        cx.notify();
    })
    .autofocus()
    .into_any_element()
}

/// One step button: the field's value moved by one step, clamped.
fn stepper<T: TypographyHost>(
    field: &Field,
    delta: i32,
    glyph: &'static str,
    model: &TypographyModel,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let field = field.clone();
    let target = model.target();
    let id = SharedString::from(format!("ty-step-{}-{delta}", field.id.key()));
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .w(px(14.0))
        .h(px(14.0))
        .rounded_md()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .cursor_pointer()
        .hover(|style| {
            style
                .bg(rgb(theme::tokens_now().hover))
                .text_color(rgb(theme::tokens_now().text))
        })
        .child(glyph)
        .on_click(cx.listener(move |this, _event, _window, cx| {
            if let Some(action) = field.stepped(delta, &target) {
                this.run_typography_action(action, cx);
            }
        }))
}

// ═══════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::panel_typography::TextRange;
    use figcraft_doc::NodeId;
    use serde_json::json;

    fn target() -> TypographyTarget {
        TypographyTarget {
            ids: vec![NodeId(7)],
            range: None,
        }
    }

    fn empty_model() -> TypographyModel {
        TypographyModel::default()
    }

    fn field(id: FieldId, model: &TypographyModel) -> Field {
        Field::read(id, model)
    }

    #[test]
    fn readings_are_per_property_and_three_ways() {
        let mut model = empty_model();
        model.font_size = Fold::from_values([24.0, 24.0]);
        assert_eq!(
            field(FieldId::FontSize, &model).reading,
            FieldReading::Value(24.0)
        );

        model.font_size = Fold::from_values([24.0, 12.0]);
        let mixed = field(FieldId::FontSize, &model);
        assert_eq!(mixed.reading, FieldReading::Mixed);
        assert_eq!(mixed.text(), MIXED);
        assert_eq!(mixed.suffix(), "");

        model.font_size = Fold::default();
        let unset = field(FieldId::FontSize, &model);
        assert_eq!(unset.reading, FieldReading::Unset);
        assert_eq!(unset.text(), NOT_SET);
        assert_eq!(unset.suffix(), "");
    }

    #[test]
    fn a_line_height_reads_its_unit_and_suffix() {
        let mut model = empty_model();
        model.line_height = Fold::One(LineHeight::Percent(150.0));
        let percent = field(FieldId::LineHeight, &model);
        assert_eq!(percent.reading, FieldReading::Value(150.0));
        assert_eq!(percent.unit, Some(FieldUnit::Percent));
        assert_eq!(percent.text(), "150");
        assert_eq!(percent.suffix(), "%");

        model.line_height = Fold::One(LineHeight::Auto);
        let auto = field(FieldId::LineHeight, &model);
        assert_eq!(auto.reading, FieldReading::Unset);
        assert_eq!(auto.unit, Some(FieldUnit::Auto));
        assert_eq!(auto.text(), AUTO);
        assert_eq!(auto.suffix(), "");

        model.line_height = Fold::One(LineHeight::Pixels(24.0));
        let pixels = field(FieldId::LineHeight, &model);
        assert_eq!(pixels.reading, FieldReading::Value(24.0));
        assert_eq!(pixels.suffix(), "");
    }

    #[test]
    fn a_path_start_reads_and_writes_percent() {
        let mut model = empty_model();
        model.path_start = Fold::One(0.25);
        let start = field(FieldId::PathStart, &model);
        assert_eq!(start.reading, FieldReading::Value(25.0));
        assert_eq!(start.text(), "25");
        assert_eq!(start.suffix(), "%");
        assert_eq!(start.parse("50"), Some(TypographyEdit::PathStart(0.5)));
        assert_eq!(start.parse("150"), None);
    }

    #[test]
    fn a_bare_number_keeps_the_current_unit() {
        assert_eq!(
            FieldId::LineHeight.parse(Some(FieldUnit::Percent), "120"),
            Some(TypographyEdit::LineHeight(LineHeight::Percent(120.0)))
        );
        assert_eq!(
            FieldId::LineHeight.parse(Some(FieldUnit::Pixels), "120"),
            Some(TypographyEdit::LineHeight(LineHeight::Pixels(120.0)))
        );
        assert_eq!(FieldId::LineHeight.parse(None, ""), None);
        assert_eq!(
            FieldId::LineHeight.parse(Some(FieldUnit::Auto), ""),
            Some(TypographyEdit::LineHeight(LineHeight::Auto))
        );
        assert_eq!(
            FieldId::LetterSpacing.parse(Some(FieldUnit::Pixels), "2"),
            Some(TypographyEdit::LetterSpacing(LetterSpacing::Pixels(2.0)))
        );
        assert_eq!(
            FieldId::LetterSpacing.parse(None, "2"),
            Some(TypographyEdit::LetterSpacing(LetterSpacing::Percent(2.0)))
        );
    }

    #[test]
    fn the_grammar_rejects_what_the_engine_would() {
        assert_eq!(FieldId::FontSize.parse(None, "abc"), None);
        assert_eq!(FieldId::FontSize.parse(None, "inf"), None);
        assert_eq!(FieldId::MaxLines.parse(None, "-1"), None);
        assert_eq!(
            FieldId::MaxLines.parse(None, "2.6"),
            Some(TypographyEdit::MaxLines(3))
        );
    }

    #[test]
    fn the_spec_clamps_at_commit() {
        assert_eq!(
            FieldId::FontSize.parse(None, "0"),
            Some(TypographyEdit::FontSize(1.0))
        );
        assert_eq!(
            FieldId::FontSize.parse(None, "9000"),
            Some(TypographyEdit::FontSize(5000.0))
        );
        assert_eq!(
            FieldId::ParagraphSpacing.parse(None, "99999"),
            Some(TypographyEdit::ParagraphSpacing(10_000.0))
        );
        assert_eq!(
            FieldId::ParagraphSpacing.parse(None, "-4"),
            Some(TypographyEdit::ParagraphSpacing(0.0))
        );
    }

    #[test]
    fn stepping_stays_inside_the_spec() {
        let mut model = empty_model();
        model.font_size = Fold::One(24.0);
        assert_eq!(
            field(FieldId::FontSize, &model).stepped(1, &target()),
            Some(TypographyAction::Edit {
                edit: TypographyEdit::FontSize(25.0),
                target: target(),
            })
        );
        model.font_size = Fold::One(5000.0);
        assert_eq!(
            field(FieldId::FontSize, &model).stepped(1, &target()),
            Some(TypographyAction::Edit {
                edit: TypographyEdit::FontSize(5000.0),
                target: target(),
            })
        );
        model.max_lines = Fold::One(0);
        assert_eq!(
            field(FieldId::MaxLines, &model).stepped(-1, &target()),
            Some(TypographyAction::Edit {
                edit: TypographyEdit::MaxLines(0),
                target: target(),
            })
        );
    }

    #[test]
    fn commands_use_the_engine_spelling() {
        let mut model = empty_model();
        model.font_size = Fold::One(24.0);
        let (id, params) = field(FieldId::FontSize, &model)
            .command("24", &target())
            .unwrap();
        assert_eq!(id, "node.set");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["props"]["fontSize"], json!(24.0));

        model.line_height = Fold::One(LineHeight::Percent(150.0));
        let (id, params) = field(FieldId::LineHeight, &model)
            .command("150", &target())
            .unwrap();
        assert_eq!(id, "node.set");
        assert_eq!(params["props"]["lineHeight"], json!("150%"));
    }

    #[test]
    fn a_range_edit_goes_through_text_style() {
        let mut model = empty_model();
        model.line_height = Fold::One(LineHeight::Pixels(32.0));
        let target = TypographyTarget {
            ids: vec![NodeId(7)],
            range: Some(TextRange {
                id: NodeId(7),
                start: 2,
                end: 5,
            }),
        };
        let (id, params) = field(FieldId::LineHeight, &model)
            .command("32", &target)
            .unwrap();
        assert_eq!(id, "text.style");
        assert_eq!(params["id"], json!(7));
        assert_eq!(params["start"], json!(2));
        assert_eq!(params["end"], json!(5));
        assert_eq!(params["lineHeight"], json!(32.0));
    }

    #[test]
    fn a_draft_commits_through_the_spec() {
        let mut state = TypographyPanelState::new();
        state.draft = Some(TypographyDraft {
            field: TypographyField::ParagraphSpacing,
            text: String::new(),
            select_all: true,
            target: target(),
            unit: None,
        });
        for key in ["9", "9", "9", "9", "9"] {
            assert_eq!(draft_key(&mut state, key), None);
        }
        assert_eq!(
            draft_key(&mut state, "enter"),
            Some(TypographyAction::Edit {
                edit: TypographyEdit::ParagraphSpacing(10_000.0),
                target: target(),
            })
        );
        assert!(state.draft.is_none());
    }

    #[test]
    fn escape_gives_the_draft_up() {
        let mut state = TypographyPanelState::new();
        state.draft = Some(TypographyDraft {
            field: TypographyField::MaxLines,
            text: "3".to_owned(),
            select_all: true,
            target: target(),
            unit: None,
        });
        assert_eq!(draft_key(&mut state, "escape"), None);
        assert!(state.draft.is_none());
    }
}
