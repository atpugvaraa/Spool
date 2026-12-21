//! Typography axes: the variable-font axes of the Typography panel.
//!
//! Ported from figcraft's `ui-egui/src/panels/typography/axes.rs`, which is the
//! specification: a row per visible axis, the value the selection shows, a
//! slider over the axis range, a field to type a value into, and a way back to
//! the values the font style implies.
//!
//! # What this module owns
//!
//! Two things, in one file because they are one thing:
//!
//! 1. **The model.** [`AxisRow`] is one axis as the panel shows it: its tag,
//!    its name, its bounds, its default and the value the selection reads as a
//!    [`Fold`]. [`AxesModel::read`] builds the rows from the panel's
//!    [`TypographyModel`] and the [`Face`] the shown styles use, hiding the
//!    axes the font asks apps not to show. [`AxisChange`] is one change the
//!    rows ask for, and [`AxisChange::command`] is the engine command it
//!    becomes.
//! 2. **The drawing.** [`axes`] draws the family, one row per axis and the
//!    reset row, in the Typography panel's field style: a label, a
//!    click-to-set slider track and a value box. [`AxesState`] is the text
//!    being typed into a value box, and [`AxesState::key`] is one keystroke
//!    against it.
//!
//! # Reuse
//!
//! [`Fold`] is the Inspector's three-state fold and [`TextDraft`] is its text
//! buffer grammar; neither is copied here. The command that sets one axis is
//! [`super::panel_typography`]'s `TypographyEdit::Variation`, so the row and
//! the rest of the panel can never disagree about the engine's spelling.
//!
//! # The values
//!
//! An axis value is the style's own override when it has one and the value the
//! face implies for the style otherwise; `Face::axis_values` is the engine's
//! answer, so this module never re-derives a named instance. A style drawn by
//! another face (a separate italic file, say) has no value for this face's
//! axes, and a selection that mixes it with the shown face reads as
//! [`Fold::Mixed`] rather than as a value nobody chose. The same is true when
//! two styles disagree.
//!
//! Axis values snap to whole numbers on wide axes (weight, width…) and tenths
//! on narrow ones, exactly as the reference's `round_axis` does.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_text::{Axis, Face};
use gpui::prelude::*;
use gpui::{
    div, px, relative, rgb, AnyElement, Bounds, Context, Div, MouseButton, Pixels, SharedString,
};
use serde_json::{Map, Value as JsonValue};

use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;
use crate::theme;

use super::panel_typography::{
    typography_command, TypographyEdit, TypographyModel, TypographyTarget, MIXED, NOT_SET,
};
use super::ui;

/// The callback a track runs when an axis changes.
type AxisAction<T> = Rc<dyn Fn(AxisChange, &mut T, &mut Context<T>)>;

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// One variable-font axis as the panel shows it.
///
/// The value is a [`Fold`] rather than an `Option`: a disagreement about the
/// axis and an absence of any reading are different answers, and the row shows
/// different words for them.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisRow {
    /// The four-character OpenType tag (`wght`, `wdth`, `opsz`…).
    pub tag: String,
    /// The axis name from the font.
    pub name: String,
    /// The smallest value the axis takes.
    pub min: f64,
    /// The largest value the axis takes.
    pub max: f64,
    /// The value the font draws at when nothing overrides it.
    pub default: f64,
    /// The value the selection reads as.
    pub current: Fold<f64>,
}

impl AxisRow {
    /// Every visible axis, in the font's order.
    ///
    /// `per_style` holds one reading per shown style: that style's axis values
    /// when it is drawn by this face, `None` when it is not. A hidden axis is
    /// not a row at all: the font asked apps not to show it.
    pub fn rows(axes: &[Axis], per_style: &[Option<Vec<f64>>]) -> Vec<Self> {
        axes.iter()
            .enumerate()
            .filter(|(_, axis)| !axis.hidden)
            .map(|(index, axis)| Self::read(axis, index, per_style))
            .collect()
    }

    /// One axis row, at `index` in the face's axis list.
    pub fn read(axis: &Axis, index: usize, per_style: &[Option<Vec<f64>>]) -> Self {
        Self {
            tag: axis.tag.clone(),
            name: axis.name.clone(),
            min: axis.min,
            max: axis.max,
            default: axis.default,
            current: fold_axis(per_style, index),
        }
    }

    /// Whether this is a wide axis (weight, width) rather than a narrow one
    /// (slant, optical size). The reference decides precision from the range.
    fn is_wide(&self) -> bool {
        self.max - self.min > 20.0
    }

    /// How much one step changes the value.
    ///
    /// A wide axis (weight, width) steps by one; a narrow one (slant, optical
    /// size) by a tenth. The reference decides this from the range's width.
    pub fn step(&self) -> f64 {
        if self.is_wide() {
            1.0
        } else {
            0.1
        }
    }

    /// A value snapped to the axis's precision.
    pub fn round(&self, value: f64) -> f64 {
        if self.is_wide() {
            value.round()
        } else {
            (value * 10.0).round() / 10.0
        }
    }

    /// A value snapped and kept inside the axis's range.
    ///
    /// A value no number can express (NaN, an infinity) falls back to the
    /// font's default, which is what `Axis::clamp` does in the engine. Reversed
    /// or non-finite bounds are malformed font data, and fall back to the
    /// default too rather than letting `f64::clamp` panic.
    pub fn clamp(&self, value: f64) -> f64 {
        if !(self.min.is_finite() && self.max.is_finite()) || self.min > self.max {
            return self.default;
        }
        if value.is_finite() {
            self.round(value).clamp(self.min, self.max)
        } else {
            self.default
        }
    }

    /// The value the slider knob sits at: the agreed value, or the font's
    /// default when the selection disagrees or has no reading.
    pub fn shown(&self) -> f64 {
        self.round(self.current.value().unwrap_or(self.default))
    }

    /// Where the knob sits on the track, from 0 at the minimum to 1 at the
    /// maximum.
    pub fn track_fraction(&self) -> f64 {
        self.fraction_of(self.shown())
    }

    /// Where a value sits on the track, clamped to it.
    pub fn fraction_of(&self, value: f64) -> f64 {
        let span = self.max - self.min;
        if !span.is_finite() || span <= 0.0 || !value.is_finite() {
            0.0
        } else {
            ((value - self.min) / span).clamp(0.0, 1.0)
        }
    }

    /// The value at a point on the track, snapped and clamped.
    pub fn value_at(&self, fraction: f64) -> f64 {
        let fraction = fraction.clamp(0.0, 1.0);
        self.clamp(self.min + fraction * (self.max - self.min))
    }

    /// The value as the panel writes it: a number, or the word for a
    /// disagreement or an absence.
    pub fn text(&self) -> String {
        match self.current {
            Fold::One(value) => figcraft_doc::trim_num(self.round(value)),
            Fold::Mixed => MIXED.to_owned(),
            Fold::Unset => NOT_SET.to_owned(),
        }
    }
}

/// One axis across the shown styles.
///
/// An empty reading is [`Fold::Unset`]; a style drawn by another face is a
/// disagreement, not an absence, because there is a style whose value is
/// unknown to this face. Values within a billionth are the same value: the
/// engine stores axis values as `f64`s and a named instance's coordinate need
/// not be bit-identical to the one a style recorded.
fn fold_axis(per_style: &[Option<Vec<f64>>], index: usize) -> Fold<f64> {
    let readings: Vec<Option<f64>> = per_style
        .iter()
        .map(|values| {
            values
                .as_ref()
                .and_then(|values| values.get(index).copied())
        })
        .collect();
    if readings.is_empty() || readings.iter().all(Option::is_none) {
        return Fold::Unset;
    }
    let Some(first) = readings[0] else {
        return Fold::Mixed;
    };
    if readings
        .iter()
        .all(|value| value.is_some_and(|value| (value - first).abs() < 1e-9))
    {
        Fold::One(first)
    } else {
        Fold::Mixed
    }
}

/// The axes of the font the selection is shown in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AxesModel {
    /// The family the axes belong to.
    pub family: String,
    /// The visible axes, in the font's order.
    pub axes: Vec<AxisRow>,
    /// Whether any shown style records an axis override, so there is
    /// something to reset.
    pub has_variations: bool,
}

impl AxesModel {
    /// Read the axes out of the panel's model and the face it shows.
    ///
    /// A style drawn by another face has no reading for this face's axes; it
    /// makes the axis mixed rather than silently agreeing with the others.
    pub fn read(model: &TypographyModel, face: &Face) -> Self {
        let per_style: Vec<Option<Vec<f64>>> = model
            .styles
            .iter()
            .map(|style| {
                figcraft_text::find_face(&style.font_family, &style.font_style)
                    .filter(|found| found.id == face.id)
                    .map(|_| face.axis_values(style))
            })
            .collect();
        Self {
            family: face.family.clone(),
            axes: AxisRow::rows(&face.axes, &per_style),
            has_variations: model
                .styles
                .iter()
                .any(|style| !style.variations.is_empty()),
        }
    }

    /// The row for `tag`, if the face has that axis.
    pub fn row(&self, tag: &str) -> Option<&AxisRow> {
        self.axes.iter().find(|axis| axis.tag == tag)
    }

    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.axes.is_empty() && !self.has_variations
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The changes
// ═══════════════════════════════════════════════════════════════════════════

/// One change the axes ask the engine to make.
#[derive(Clone, Debug, PartialEq)]
pub enum AxisChange {
    /// One axis set to a value.
    Set {
        /// The four-character OpenType tag.
        tag: String,
        /// The axis value.
        value: f64,
    },
    /// Every axis back to the values the font style implies.
    Reset,
}

impl AxisChange {
    /// The engine command and its parameters.
    ///
    /// A set is the panel's own variation edit, so it is built by the panel's
    /// command builder. A reset is `text.setVariations` with an empty map and
    /// `replace: true`: the engine drops every recorded override instead of
    /// merging a `null` per axis, which would leave an axis the map never
    /// names alone.
    pub fn command(&self, target: &TypographyTarget) -> (String, JsonValue) {
        match self {
            Self::Set { tag, value } => typography_command(
                &TypographyEdit::Variation {
                    tag: tag.clone(),
                    value: Some(*value),
                },
                target,
            ),
            Self::Reset => {
                let ids =
                    JsonValue::Array(target.ids.iter().map(|id| JsonValue::from(id.0)).collect());
                let mut params = Map::new();
                params.insert("ids".to_owned(), ids);
                params.insert("variations".to_owned(), JsonValue::Object(Map::new()));
                params.insert("replace".to_owned(), JsonValue::Bool(true));
                ("text.setVariations".to_owned(), JsonValue::Object(params))
            }
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The draft
// ═══════════════════════════════════════════════════════════════════════════

/// The axis value being typed into.
///
/// A buffer, not a second copy of the axis: the value becomes real only when
/// Enter hands it to the engine. The text arrives selected, so the first
/// keystroke replaces it rather than appending to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AxisDraft {
    /// The axis the buffer belongs to.
    pub tag: String,
    /// The text as typed.
    pub text: String,
    /// Whether the text is selected, so the next keystroke replaces it.
    pub select_all: bool,
}

impl AxisDraft {
    /// The draft for one row, over the value it shows.
    pub fn of(row: &AxisRow) -> Self {
        Self {
            tag: row.tag.clone(),
            text: row.text(),
            select_all: true,
        }
    }
}

/// The axes section's own state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AxesState {
    /// The value being typed, if any.
    pub draft: Option<AxisDraft>,
}

impl AxesState {
    /// The state a section starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the section is part-way through something.
    pub fn is_busy(&self) -> bool {
        self.draft.is_some()
    }

    /// Open a row's value box for typing, with the value selected.
    pub fn open(&mut self, row: &AxisRow) {
        self.draft = Some(AxisDraft::of(row));
    }

    /// Give up whatever was being typed.
    ///
    /// Returns whether anything was given up, so the editor's Escape ladder
    /// knows the key was consumed.
    pub fn cancel(&mut self) -> bool {
        self.draft.take().is_some()
    }

    /// One keystroke against the open draft.
    ///
    /// [`TextDraft`]'s grammar edits the buffer; Enter commits it through the
    /// row's bounds, Escape gives it up, and every other key is the buffer's.
    /// Returns the change Enter asked for, if any.
    pub fn key(&mut self, key: &str, model: &AxesModel) -> Option<AxisChange> {
        let outcome = {
            let draft = self.draft.as_mut()?;
            TextDraft::edit(&mut draft.text, &mut draft.select_all, key)
        };
        match outcome {
            KeyOutcome::Commit => self.commit(model),
            KeyOutcome::Cancel => {
                self.draft.take();
                None
            }
            KeyOutcome::Consumed | KeyOutcome::Ignored => None,
        }
    }

    /// Commit the open draft: its text as the value the model's row clamps.
    ///
    /// `None` when nothing is open, the row is gone, or the text is not a
    /// number. The draft is given up either way, as Enter always closed it.
    pub fn commit(&mut self, model: &AxesModel) -> Option<AxisChange> {
        let draft = self.draft.take()?;
        let row = model.row(&draft.tag)?;
        let value: f64 = draft.text.trim().parse().ok()?;
        Some(AxisChange::Set {
            tag: draft.tag,
            value: row.clamp(value),
        })
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The drawing
// ═══════════════════════════════════════════════════════════════════════════

/// How tall the slider's clickable row is.
pub const TRACK_ROW: f32 = 16.0;

/// How thick the slider's track is.
pub const TRACK_HEIGHT: f32 = 4.0;

/// The diameter of the slider's knob.
pub const KNOB: f32 = 10.0;

/// How wide the value box is.
pub const VALUE_WIDTH: f32 = 52.0;

/// The variable-font axes of the Typography section.
///
/// The family's name, then one row per visible axis, then the reset row when
/// the styles record an override. `action` runs with the change a click on a
/// track, a committed value or the reset row asks for; the surface that hosts
/// the panel decides how to run it.
pub fn axes<T: 'static>(
    model: &AxesModel,
    state: &Rc<RefCell<AxesState>>,
    action: impl Fn(AxisChange, &mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Div {
    let mut column = div().flex().flex_col().gap_2();
    if model.is_empty() {
        return column;
    }
    let action: AxisAction<T> = Rc::new(action);
    column = column.child(
        div()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(model.family.clone()),
    );
    for row in &model.axes {
        column = column.child(axis_row(row, model, state, Rc::clone(&action), cx));
    }
    if model.has_variations {
        let action = Rc::clone(&action);
        column = column.child(
            ui::glyph("ty-axis-reset", "Reset to style").on_click(cx.listener(
                move |host, _: &gpui::ClickEvent, _window, cx| {
                    action(AxisChange::Reset, host, cx);
                },
            )),
        );
    }
    column
}

/// One axis row: its name, a click-to-set track and its value box.
fn axis_row<T: 'static>(
    row: &AxisRow,
    model: &AxesModel,
    state: &Rc<RefCell<AxesState>>,
    action: AxisAction<T>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let draft_text = {
        let state = state.borrow();
        state
            .draft
            .as_ref()
            .filter(|draft| draft.tag == row.tag)
            .map(|draft| draft.text.clone())
    };
    let active = draft_text.is_some();
    let shown = draft_text.unwrap_or_else(|| row.text());
    div()
        .id(SharedString::from(format!("ty-axis-{}", row.tag)))
        .debug_selector({
            let tag = row.tag.clone();
            move || format!("ty-axis-{tag}")
        })
        .flex()
        .flex_row()
        .items_center()
        .gap_2()
        .h(px(24.0))
        .child(
            div()
                .w(px(74.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(row.name.clone()),
        )
        .child(track(row, Rc::clone(&action), cx))
        .child(value_box(row, active, &shown, state, action, model, cx))
}

/// The slider track: a bar with the value filled, a knob and a tick at the
/// font's default. A click sets the axis to the value under the pointer.
fn track<T: 'static>(
    row: &AxisRow,
    action: AxisAction<T>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let fraction = row.track_fraction();
    let default = row.fraction_of(row.default);
    let bounds: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let painted = Rc::clone(&bounds);
    let row = row.clone();
    let tag = row.tag.clone();
    div()
        .on_children_prepainted(move |children, _window, _cx| {
            if let Some(bounds) = children.first() {
                *painted.borrow_mut() = Some(*bounds);
            }
        })
        .id(SharedString::from(format!("ty-axis-track-{tag}")))
        .debug_selector(move || format!("ty-axis-track-{tag}"))
        .flex_1()
        .h(px(TRACK_ROW))
        .flex()
        .items_center()
        .cursor_pointer()
        .child(
            div()
                .relative()
                .w_full()
                .h(px(TRACK_HEIGHT))
                .rounded_full()
                .bg(rgb(theme::tokens_now().border))
                .child(
                    // The tick at the font's default, under the fill so the
                    // value wins when they meet.
                    div()
                        .absolute()
                        .top(px(-2.0))
                        .bottom(px(-2.0))
                        .left(relative(default as f32))
                        .w(px(1.0))
                        .bg(rgb(theme::tokens_now().text_tertiary)),
                )
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(relative(fraction as f32))
                        .rounded_full()
                        .bg(rgb(theme::tokens_now().accent))
                        .child(
                            div()
                                .absolute()
                                .right(px(-KNOB / 2.0))
                                .top(px((TRACK_HEIGHT - KNOB) / 2.0))
                                .size(px(KNOB))
                                .rounded_full()
                                .border_1()
                                .border_color(rgb(theme::tokens_now().bg))
                                .bg(rgb(theme::tokens_now().text)),
                        ),
                ),
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |host, event: &gpui::MouseDownEvent, _window, cx| {
                let Some(bounds) = *bounds.borrow() else {
                    return;
                };
                if bounds.size.width <= px(0.0) {
                    return;
                }
                let fraction =
                    ((event.position.x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0);
                action(
                    AxisChange::Set {
                        tag: row.tag.clone(),
                        value: row.value_at(f64::from(fraction)),
                    },
                    host,
                    cx,
                );
            }),
        )
}

/// The value box: the number, or the word for a disagreement, and the buffer
/// while it is being typed into.
fn value_box<T: 'static>(
    row: &AxisRow,
    active: bool,
    shown: &str,
    state: &Rc<RefCell<AxesState>>,
    action: AxisAction<T>,
    model: &AxesModel,
    cx: &mut Context<T>,
) -> AnyElement {
    // The open draft is the field: the row's buffer is what is typed into,
    // through gpui-component's Input instead of a hand-routed div.
    if active {
        let (typed, entered, escaped) = (Rc::clone(state), Rc::clone(state), Rc::clone(state));
        let entered_model = model.clone();
        let selector = format!("ty-axis-field-{}", row.tag);
        return div()
            .w(px(VALUE_WIDTH))
            .child(
                ui::text_field(
                    selector,
                    shown,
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
                    if let Some(change) = entered.borrow_mut().commit(&entered_model) {
                        action(change, host, cx);
                    }
                    cx.notify();
                })
                .on_escape(move |_: &mut T, cx| {
                    escaped.borrow_mut().cancel();
                    cx.notify();
                })
                .autofocus(),
            )
            .into_any_element();
    }
    let row = row.clone();
    let state = Rc::clone(state);
    div()
        .id(SharedString::from(format!("ty-axis-field-{}", row.tag)))
        .debug_selector({
            let tag = row.tag.clone();
            move || format!("ty-axis-field-{tag}")
        })
        .flex()
        .items_center()
        .justify_center()
        .w(px(VALUE_WIDTH))
        .h(px(20.0))
        .rounded_md()
        .border_1()
        .border_color(rgb(if active {
            theme::tokens_now().accent
        } else {
            theme::tokens_now().border
        }))
        .bg(rgb(if active {
            theme::tokens_now().selected_row
        } else {
            theme::tokens_now().panel
        }))
        .text_size(px(11.0))
        .text_color(rgb(theme::tokens_now().text))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(SharedString::from(shown.to_owned()))
        .on_click(
            cx.listener(move |_host, _: &gpui::ClickEvent, _window, cx| {
                state.borrow_mut().open(&row);
                cx.notify();
            }),
        )
        .into_any_element()
}

// ═══════════════════════════════════════════════════════════════════════════
// Tests
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeId;
    use serde_json::json;

    fn axis(tag: &str, min: f64, max: f64, default: f64, hidden: bool) -> Axis {
        Axis {
            tag: tag.to_owned(),
            name: tag.to_uppercase(),
            min,
            max,
            default,
            hidden,
        }
    }

    fn row(tag: &str, min: f64, max: f64, default: f64, current: Fold<f64>) -> AxisRow {
        AxisRow {
            tag: tag.to_owned(),
            name: tag.to_uppercase(),
            min,
            max,
            default,
            current,
        }
    }

    fn model(axes: Vec<AxisRow>) -> AxesModel {
        AxesModel {
            family: "Test".to_owned(),
            axes,
            has_variations: false,
        }
    }

    fn target() -> TypographyTarget {
        TypographyTarget {
            ids: vec![NodeId(7)],
            range: None,
        }
    }

    #[test]
    fn a_wide_axis_rounds_to_whole_numbers_and_a_narrow_one_to_tenths() {
        let weight = row("wght", 100.0, 900.0, 400.0, Fold::One(437.26));
        assert_eq!(weight.round(437.26), 437.0);
        assert_eq!(weight.step(), 1.0);

        let slant = row("slnt", -10.0, 0.0, 0.0, Fold::One(-2.34));
        assert_eq!(slant.round(-2.34), -2.3);
        assert_eq!(slant.step(), 0.1);
    }

    #[test]
    fn a_value_is_clamped_to_the_axis() {
        let weight = row("wght", 100.0, 900.0, 400.0, Fold::One(400.0));
        assert_eq!(weight.clamp(9000.0), 900.0);
        assert_eq!(weight.clamp(0.0), 100.0);
        assert_eq!(weight.clamp(f64::NAN), 400.0, "no number means the default");
    }

    #[test]
    fn malformed_axis_bounds_fall_back_instead_of_panicking() {
        // A variable font can report reversed or non-finite bounds; `f64::clamp`
        // panics on both, so the axis has to refuse them first.
        let reversed = row("wght", 900.0, 100.0, 400.0, Fold::One(400.0));
        assert_eq!(reversed.clamp(500.0), 400.0);
        assert_eq!(reversed.fraction_of(500.0), 0.0);

        let nan = row("wght", f64::NAN, 900.0, 400.0, Fold::One(400.0));
        assert_eq!(nan.clamp(500.0), 400.0);
        assert_eq!(nan.fraction_of(500.0), 0.0);

        let infinite = row("wght", 100.0, f64::INFINITY, 400.0, Fold::One(400.0));
        assert_eq!(infinite.clamp(500.0), 400.0);
        assert_eq!(infinite.fraction_of(500.0), 0.0);
    }

    #[test]
    fn the_track_places_the_value_and_reads_it_back() {
        let weight = row("wght", 100.0, 900.0, 400.0, Fold::One(500.0));
        assert_eq!(weight.track_fraction(), 0.5);
        assert_eq!(weight.value_at(0.0), 100.0);
        assert_eq!(weight.value_at(0.5), 500.0);
        assert_eq!(weight.value_at(1.0), 900.0);
        assert_eq!(weight.value_at(-1.0), 100.0, "a point off the track clamps");
        assert_eq!(weight.value_at(2.0), 900.0);

        let flat = row("opsz", 14.0, 14.0, 14.0, Fold::One(14.0));
        assert_eq!(flat.track_fraction(), 0.0, "no span has no fraction");
        assert_eq!(flat.value_at(0.5), 14.0);
    }

    #[test]
    fn a_disagreement_puts_the_knob_at_the_fonts_default() {
        let weight = row("wght", 100.0, 900.0, 400.0, Fold::Mixed);
        assert_eq!(weight.shown(), 400.0);
        assert_eq!(weight.track_fraction(), (400.0 - 100.0) / 800.0);
        assert_eq!(weight.text(), MIXED);
    }

    #[test]
    fn agreeing_styles_fold_to_one_value() {
        let readings = [Some(vec![400.0]), Some(vec![400.0])];
        assert_eq!(fold_axis(&readings, 0), Fold::One(400.0));
        // The engine stores f64s: a named instance need not be bit-identical.
        let readings = [Some(vec![400.0]), Some(vec![400.0 + 1e-12])];
        assert_eq!(fold_axis(&readings, 0), Fold::One(400.0));
    }

    #[test]
    fn disagreeing_styles_fold_to_mixed() {
        let readings = [Some(vec![400.0]), Some(vec![700.0])];
        assert_eq!(fold_axis(&readings, 0), Fold::Mixed);
    }

    #[test]
    fn a_style_drawn_by_another_face_is_mixed_not_unset() {
        let readings = [Some(vec![400.0]), None];
        assert_eq!(fold_axis(&readings, 0), Fold::Mixed);
        let readings = [None, Some(vec![400.0])];
        assert_eq!(fold_axis(&readings, 0), Fold::Mixed);
    }

    #[test]
    fn no_reading_at_all_is_unset() {
        assert_eq!(fold_axis(&[], 0), Fold::Unset);
        assert_eq!(fold_axis(&[None, None], 0), Fold::Unset);
        let weight = row("wght", 100.0, 900.0, 400.0, Fold::Unset);
        assert_eq!(weight.text(), NOT_SET);
    }

    #[test]
    fn hidden_axes_are_not_rows() {
        let axes = [
            axis("wght", 100.0, 900.0, 400.0, false),
            axis("wdth", 75.0, 125.0, 100.0, true),
            axis("opsz", 8.0, 144.0, 14.0, false),
        ];
        let rows = AxisRow::rows(&axes, &[Some(vec![550.0, 100.0, 16.0])]);
        assert_eq!(
            rows.iter().map(|row| row.tag.as_str()).collect::<Vec<_>>(),
            ["wght", "opsz"]
        );
        assert_eq!(rows[0].current, Fold::One(550.0));
    }

    #[test]
    fn setting_an_axis_is_a_variation_command() {
        let change = AxisChange::Set {
            tag: "wght".to_owned(),
            value: 550.0,
        };
        let (id, params) = change.command(&target());
        assert_eq!(id, "text.setVariations");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["variations"]["wght"], json!(550.0));
        assert!(
            params.get("replace").is_none(),
            "a set merges; it does not replace"
        );
    }

    #[test]
    fn resetting_axes_replaces_every_variation() {
        let (id, params) = AxisChange::Reset.command(&target());
        assert_eq!(id, "text.setVariations");
        assert_eq!(params["ids"], json!([7]));
        assert_eq!(params["variations"], json!({}));
        assert_eq!(params["replace"], json!(true));
    }

    #[test]
    fn a_draft_starts_from_the_shown_value_selected() {
        let weight = row("wght", 100.0, 900.0, 400.0, Fold::One(437.26));
        let draft = AxisDraft::of(&weight);
        assert_eq!(draft.tag, "wght");
        assert_eq!(draft.text, "437", "the shown value is the rounded one");
        assert!(draft.select_all);
    }

    #[test]
    fn a_typed_value_commits_clamped() {
        let model = model(vec![row("wght", 100.0, 900.0, 400.0, Fold::One(400.0))]);
        let mut state = AxesState::new();
        state.open(&model.axes[0]);
        for key in ["9", "9", "9", "9"] {
            assert_eq!(state.key(key, &model), None);
        }
        assert_eq!(
            state.key("enter", &model),
            Some(AxisChange::Set {
                tag: "wght".to_owned(),
                value: 900.0,
            })
        );
        assert!(!state.is_busy());
    }

    #[test]
    fn escape_gives_the_draft_up() {
        let model = model(vec![row("wght", 100.0, 900.0, 400.0, Fold::One(400.0))]);
        let mut state = AxesState::new();
        state.open(&model.axes[0]);
        assert_eq!(state.key("escape", &model), None);
        assert!(!state.is_busy());
    }

    #[test]
    fn a_commit_that_is_not_a_number_changes_nothing() {
        let model = model(vec![row("wght", 100.0, 900.0, 400.0, Fold::One(400.0))]);
        let mut state = AxesState::new();
        state.open(&model.axes[0]);
        state.key("x", &model);
        assert_eq!(state.key("enter", &model), None);
        assert!(!state.is_busy(), "the draft is still given up");
    }

    #[test]
    fn the_section_is_empty_without_axes_or_variations() {
        assert!(model(Vec::new()).is_empty());
        let with_reset = AxesModel {
            family: "Test".to_owned(),
            axes: Vec::new(),
            has_variations: true,
        };
        assert!(!with_reset.is_empty(), "there is still something to reset");
    }
}
