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

use figcraft_doc::{LetterSpacing, LineHeight};
use serde_json::Value as JsonValue;

use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;

use super::panel_typography::{
    parse_decoration_length, parse_letter_spacing, parse_line_height, typography_command,
    SpacingUnit, TypographyAction, TypographyDraft, TypographyEdit, TypographyField,
    TypographyModel, TypographyPanelState, TypographyTarget, AUTO, MIXED, NOT_SET,
};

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
