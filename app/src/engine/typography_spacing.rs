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
use super::ui;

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
        self.field().parse(unit.map(FieldUnit::of_spacing), typed)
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
        .text_color(rgb(theme::tokens_now().text_secondary))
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
    // The open draft is the field: the panel's buffer is what is typed
    // into, through gpui-component's Input instead of a hand-routed div.
    if let Some(text) = draft_text {
        return draft_field(id, &text, state, cx);
    }
    let shown = field.text();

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
        .border_color(rgb(theme::tokens_now().border))
        .bg(rgb(theme::tokens_now().panel))
        .text_size(px(11.0))
        .text_color(rgb(theme::tokens_now().text))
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
        .child(stepper(id, field, -1, "−", model, cx))
        .child(stepper(id, field, 1, "+", model, cx));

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

/// The open spacing draft, as gpui-component's Input.
///
/// The same selector the box used is the input's. Typing writes the panel's
/// buffer, Enter commits it through the section's Enter path, and Escape gives
/// it up.
fn draft_field<T: TypographyHost>(
    id: SpacingId,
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
    use crate::engine::panel_typography::{TextRange, AUTO, MIXED, NOT_SET};
    use crate::engine::typography_fields::FieldReading;
    use figcraft_doc::NodeId;
    use serde_json::json;

    fn target() -> TypographyTarget {
        TypographyTarget {
            ids: vec![NodeId(7)],
            range: None,
        }
    }

    #[test]
    fn readings_are_per_property_and_three_ways() {
        let mut model = TypographyModel {
            line_height: Fold::One(LineHeight::Percent(150.0)),
            ..TypographyModel::default()
        };
        let height = SpacingId::LineHeight.read(&model);
        assert_eq!(height.reading, FieldReading::Value(150.0));
        assert_eq!(height.unit, Some(FieldUnit::Percent));
        assert_eq!(height.text(), "150");
        assert_eq!(height.suffix(), "%");

        model.line_height = Fold::One(LineHeight::Auto);
        let auto = SpacingId::LineHeight.read(&model);
        assert_eq!(auto.reading, FieldReading::Unset);
        assert_eq!(auto.text(), AUTO);

        model.letter_spacing =
            Fold::from_values([LetterSpacing::Pixels(2.0), LetterSpacing::Pixels(4.0)]);
        let mixed = SpacingId::LetterSpacing.read(&model);
        assert_eq!(mixed.reading, FieldReading::Mixed);
        assert_eq!(mixed.text(), MIXED);
        assert_eq!(mixed.suffix(), "");

        model.paragraph_spacing = Fold::default();
        let unset = SpacingId::ParagraphSpacing.read(&model);
        assert_eq!(unset.reading, FieldReading::Unset);
        assert_eq!(unset.text(), NOT_SET);

        model.list_spacing = Fold::One(8.0);
        assert_eq!(
            SpacingId::ListSpacing.read(&model).reading,
            FieldReading::Value(8.0)
        );
    }

    #[test]
    fn a_folded_value_reads_its_unit() {
        assert_eq!(
            line_height_unit(&Fold::One(LineHeight::Percent(150.0))),
            Some(SpacingUnit::Percent)
        );
        assert_eq!(
            line_height_unit(&Fold::One(LineHeight::Pixels(24.0))),
            Some(SpacingUnit::Pixels)
        );
        assert_eq!(
            line_height_unit(&Fold::One(LineHeight::Auto)),
            Some(SpacingUnit::Auto)
        );
        assert_eq!(line_height_unit(&Fold::Mixed), None);
        assert_eq!(line_height_unit(&Fold::Unset), None);

        assert_eq!(
            letter_spacing_unit(&Fold::One(LetterSpacing::Percent(2.0))),
            Some(SpacingUnit::Percent)
        );
        assert_eq!(
            letter_spacing_unit(&Fold::One(LetterSpacing::Pixels(2.0))),
            Some(SpacingUnit::Pixels)
        );
        assert_eq!(letter_spacing_unit(&Fold::Mixed), None);
        assert_eq!(letter_spacing_unit(&Fold::Unset), None);
    }

    #[test]
    fn a_bare_number_keeps_the_current_unit() {
        assert_eq!(
            SpacingId::LineHeight.parse(Some(SpacingUnit::Percent), "120"),
            Some(TypographyEdit::LineHeight(LineHeight::Percent(120.0)))
        );
        assert_eq!(
            SpacingId::LineHeight.parse(Some(SpacingUnit::Pixels), "120"),
            Some(TypographyEdit::LineHeight(LineHeight::Pixels(120.0)))
        );
        assert_eq!(SpacingId::LineHeight.parse(None, ""), None);
        assert_eq!(
            SpacingId::LineHeight.parse(Some(SpacingUnit::Auto), ""),
            Some(TypographyEdit::LineHeight(LineHeight::Auto))
        );
        assert_eq!(
            SpacingId::LineHeight.parse(None, "150%"),
            Some(TypographyEdit::LineHeight(LineHeight::Percent(150.0)))
        );
        assert_eq!(
            SpacingId::LetterSpacing.parse(Some(SpacingUnit::Pixels), "2"),
            Some(TypographyEdit::LetterSpacing(LetterSpacing::Pixels(2.0)))
        );
        assert_eq!(
            SpacingId::LetterSpacing.parse(None, "2"),
            Some(TypographyEdit::LetterSpacing(LetterSpacing::Percent(2.0)))
        );
        assert_eq!(
            SpacingId::LetterSpacing.parse(None, "1.5px"),
            Some(TypographyEdit::LetterSpacing(LetterSpacing::Pixels(1.5)))
        );
        // Paragraph and list spaces are plain numbers: the unit does not
        // change them.
        assert_eq!(
            SpacingId::ParagraphSpacing.parse(Some(SpacingUnit::Percent), "8"),
            Some(TypographyEdit::ParagraphSpacing(8.0))
        );
    }

    #[test]
    fn the_grammar_rejects_what_the_engine_would() {
        assert_eq!(SpacingId::LineHeight.parse(None, "abc"), None);
        assert_eq!(SpacingId::LetterSpacing.parse(None, "inf"), None);
    }

    #[test]
    fn the_spec_clamps_at_commit() {
        assert_eq!(
            SpacingId::LineHeight.parse(Some(SpacingUnit::Percent), "-4"),
            Some(TypographyEdit::LineHeight(LineHeight::Percent(0.0)))
        );
        assert_eq!(
            SpacingId::ParagraphSpacing.parse(None, "99999"),
            Some(TypographyEdit::ParagraphSpacing(10_000.0))
        );
        assert_eq!(
            SpacingId::ParagraphSpacing.parse(None, "-4"),
            Some(TypographyEdit::ParagraphSpacing(0.0))
        );
        assert_eq!(
            SpacingId::ListSpacing.parse(None, "99999"),
            Some(TypographyEdit::ListSpacing(10_000.0))
        );
        assert_eq!(
            SpacingId::ListSpacing.parse(None, "-4"),
            Some(TypographyEdit::ListSpacing(0.0))
        );
    }

    #[test]
    fn commands_use_the_engine_spelling() {
        assert_eq!(SpacingId::LineHeight.property(), "lineHeight");
        assert_eq!(SpacingId::LetterSpacing.property(), "letterSpacing");
        assert_eq!(SpacingId::ParagraphSpacing.property(), "paragraphSpacing");
        assert_eq!(SpacingId::ParagraphIndent.property(), "paragraphIndent");
        assert_eq!(SpacingId::ListSpacing.property(), "listSpacing");

        let model = TypographyModel {
            line_height: Fold::One(LineHeight::Percent(150.0)),
            ..TypographyModel::default()
        };
        let (id, params) = spacing_command(
            SpacingId::LineHeight,
            SpacingId::LineHeight.unit(&model),
            "150",
            &target(),
        )
        .unwrap();
        assert_eq!(id, "node.set");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["props"]["lineHeight"], json!("150%"));

        let (_, params) =
            spacing_command(SpacingId::ParagraphSpacing, None, "8", &target()).unwrap();
        assert_eq!(params["props"]["paragraphSpacing"], json!(8.0));

        let (_, params) =
            spacing_command(SpacingId::ParagraphIndent, None, "8", &target()).unwrap();
        assert_eq!(params["props"]["paragraphIndent"], json!(8.0));

        let (_, params) = spacing_command(SpacingId::ListSpacing, None, "8", &target()).unwrap();
        assert_eq!(params["props"]["listSpacing"], json!(8.0));

        assert_eq!(
            spacing_prop(SpacingId::LetterSpacing, Some(SpacingUnit::Percent), "2"),
            Some(("letterSpacing", json!("2%")))
        );
    }

    #[test]
    fn a_range_edit_goes_through_text_style() {
        let target = TypographyTarget {
            ids: vec![NodeId(7)],
            range: Some(TextRange {
                id: NodeId(7),
                start: 1,
                end: 3,
            }),
        };
        let (id, params) = spacing_command(
            SpacingId::LetterSpacing,
            Some(SpacingUnit::Pixels),
            "3",
            &target,
        )
        .unwrap();
        assert_eq!(id, "text.style");
        assert_eq!(params["id"], json!(7));
        assert_eq!(params["start"], json!(1));
        assert_eq!(params["end"], json!(3));
        assert_eq!(params["letterSpacing"], json!(3.0));
    }

    #[test]
    fn a_draft_commits_through_the_field() {
        let mut state = TypographyPanelState::new();
        state.draft = Some(TypographyDraft {
            field: TypographyField::LineHeight,
            text: String::new(),
            select_all: true,
            target: target(),
            unit: Some(SpacingUnit::Percent),
        });
        for key in ["1", "5", "0"] {
            assert_eq!(draft_key(&mut state, key), None);
        }
        assert_eq!(
            draft_key(&mut state, "enter"),
            Some(TypographyAction::Edit {
                edit: TypographyEdit::LineHeight(LineHeight::Percent(150.0)),
                target: target(),
            })
        );
        assert!(state.draft.is_none());
    }

    #[test]
    fn escape_gives_the_draft_up() {
        let mut state = TypographyPanelState::new();
        state.draft = Some(TypographyDraft {
            field: TypographyField::ListSpacing,
            text: "12".to_owned(),
            select_all: true,
            target: target(),
            unit: None,
        });
        assert_eq!(draft_key(&mut state, "escape"), None);
        assert!(state.draft.is_none());
    }

    #[test]
    fn a_draft_of_another_field_is_left_alone() {
        let mut state = TypographyPanelState::new();
        state.draft = Some(TypographyDraft {
            field: TypographyField::MaxLines,
            text: "3".to_owned(),
            select_all: true,
            target: target(),
            unit: None,
        });
        assert_eq!(draft_key(&mut state, "enter"), None);
        assert!(state.draft.is_some());
    }

    #[test]
    fn every_spacing_field_is_drawn_once() {
        let drawn: Vec<SpacingId> = ROWS.iter().flat_map(|row| row.iter().copied()).collect();
        assert_eq!(drawn, SpacingId::ALL);
    }

    #[test]
    fn stepping_stays_inside_the_spec() {
        let model = TypographyModel {
            list_spacing: Fold::One(10_000.0),
            ..TypographyModel::default()
        };
        assert_eq!(
            SpacingId::ListSpacing.read(&model).stepped(1, &target()),
            Some(TypographyAction::Edit {
                edit: TypographyEdit::ListSpacing(10_000.0),
                target: target(),
            })
        );
    }
}
