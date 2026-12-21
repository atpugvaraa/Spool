//! The Scale tool's panel, model side.
//!
//! Ported from figcraft's `ui-egui/src/panels/scale_panel.rs`: the model, the
//! command builders and the panel that draws them -- a 3 × 3 anchor grid, a
//! factor field, and Enter to commit.
//!
//! # The engine does the work
//!
//! Every edit is an engine command, with the engine's own parameter names:
//!
//! | command | params |
//! |---|---|
//! | `transform.scale` | `ids`, `factor`, `cx`, `cy` (the pivot; default top-left) |
//! | `tool.scaleAnchor` | `anchor` (`tl\|t\|tr\|l\|c\|r\|bl\|b\|br`) |
//! | `tool.set` | `tool: "move"` |
//!
//! `transform.scale` is what makes the tool more than a resize: strokes,
//! effects, corner radii and text scale with the layers. The anchor is the
//! engine's `tool.scaleAnchor`, the point of the selection that stays put.
//!
//! # The model
//!
//! [`ScaleModel`] is the selection's bounds as one [`Fold`] (a rectangle when
//! the selection has bounds, *Not set* when it has none) plus the chosen
//! [`Anchor`]. [`usable_factor`] and [`side_factor`] are the panel's one rule
//! for what a factor may be: a finite number above zero, not about 1, clamped
//! to the engine-friendly 0.01–100. [`commands`] turns a committed factor into
//! the batch Enter runs: scale, remember the anchor, hand the canvas back to
//! Move.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{Document, NodeId};
use figcraft_geom::kurbo;
use gpui::{
    div, prelude::*, px, rgb, AnyElement, Context, FocusHandle, FontWeight, IntoElement,
    KeyDownEvent, SharedString,
};
use serde_json::{json, Value};

use crate::engine::ui;
use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;
use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The anchor
// ═══════════════════════════════════════════════════════════════════════════

/// The point of the selection that stays put while scaling: a 3 × 3 grid,
/// named the way the engine spells it (`tl` … `br`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Anchor {
    /// Top left.
    Tl,
    /// Top centre.
    T,
    /// Top right.
    Tr,
    /// Middle left.
    L,
    /// Centre. The default, as `tool.scaleAnchor` defaults to `c`.
    #[default]
    C,
    /// Middle right.
    R,
    /// Bottom left.
    Bl,
    /// Bottom centre.
    B,
    /// Bottom right.
    Br,
}

impl Anchor {
    /// All nine anchors in reading order: left to right, top to bottom.
    pub const ALL: [Self; 9] = [
        Self::Tl,
        Self::T,
        Self::Tr,
        Self::L,
        Self::C,
        Self::R,
        Self::Bl,
        Self::B,
        Self::Br,
    ];

    /// The engine's spelling of this anchor, the one `tool.scaleAnchor` takes.
    pub fn name(self) -> &'static str {
        match self {
            Self::Tl => "tl",
            Self::T => "t",
            Self::Tr => "tr",
            Self::L => "l",
            Self::C => "c",
            Self::R => "r",
            Self::Bl => "bl",
            Self::B => "b",
            Self::Br => "br",
        }
    }

    /// The pivot for scaling `bounds` about this anchor, in page coordinates.
    pub fn point(self, bounds: kurbo::Rect) -> (f64, f64) {
        let (fx, fy) = self.fractions();
        (
            bounds.x0 + bounds.width() * fx,
            bounds.y0 + bounds.height() * fy,
        )
    }

    /// Where the anchor sits inside the bounds: 0 start, 0.5 middle, 1 end.
    fn fractions(self) -> (f64, f64) {
        let fx = match self {
            Self::Tl | Self::L | Self::Bl => 0.0,
            Self::T | Self::C | Self::B => 0.5,
            Self::Tr | Self::R | Self::Br => 1.0,
        };
        let fy = match self {
            Self::Tl | Self::T | Self::Tr => 0.0,
            Self::L | Self::C | Self::R => 0.5,
            Self::Bl | Self::B | Self::Br => 1.0,
        };
        (fx, fy)
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// What the Scale panel shows: the selection's union bounds and the anchor.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScaleModel {
    /// The union of the selection's bounds; *Not set* when nothing selected
    /// has bounds.
    pub bounds: Fold<kurbo::Rect>,
    /// The point that stays put. Centre until the user picks another.
    pub anchor: Anchor,
}

impl ScaleModel {
    /// Read the model from the document.
    ///
    /// The anchor is the engine's tool state, which this model does not read:
    /// it stays [`Anchor::C`], the engine's own default, until a later slice
    /// threads the session's `tool.scale_anchor` through.
    pub fn read(doc: &Document, selection: &[NodeId]) -> Self {
        Self {
            bounds: doc.bounds_of(selection).into(),
            anchor: Anchor::default(),
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The factor
// ═══════════════════════════════════════════════════════════════════════════

/// A factor worth running: finite, above zero, not about 1 (nothing would
/// change), clamped to 0.01–100.
///
/// `None` for anything else, so a bad number in a field does nothing rather
/// than emptying the selection.
pub fn usable_factor(factor: f64) -> Option<f64> {
    if !factor.is_finite() || factor <= 0.0 || (factor - 1.0).abs() <= 1e-9 {
        return None;
    }
    Some(factor.clamp(0.01, 100.0))
}

/// The factor that turns `side` into `target`, e.g. a width field: the typed
/// width over the selection's width.
///
/// `None` when `side` is not a usable side (not finite, or zero), so a
/// degenerate bounds cannot divide by zero.
pub fn side_factor(side: f64, target: f64) -> Option<f64> {
    if !side.is_finite() || side == 0.0 {
        return None;
    }
    usable_factor(target / side)
}

// ═══════════════════════════════════════════════════════════════════════════
// The commands
// ═══════════════════════════════════════════════════════════════════════════

/// One engine command the Scale panel can run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScaleCommand {
    /// `transform.scale`: scale the selection by `factor` about `pivot`.
    Scale { factor: f64, pivot: (f64, f64) },
    /// `tool.scaleAnchor`: remember which point stays put.
    Anchor(Anchor),
    /// `tool.set` back to the Move tool.
    MoveTool,
}

impl ScaleCommand {
    /// The engine's command id.
    pub fn id(self) -> &'static str {
        match self {
            Self::Scale { .. } => "transform.scale",
            Self::Anchor(_) => "tool.scaleAnchor",
            Self::MoveTool => "tool.set",
        }
    }

    /// The command's params object.
    ///
    /// `selection` is the ids `transform.scale` targets; the other commands
    /// ignore it.
    pub fn params(self, selection: &[NodeId]) -> Value {
        match self {
            Self::Scale { factor, pivot } => json!({
                "ids": selection,
                "factor": factor,
                "cx": pivot.0,
                "cy": pivot.1,
            }),
            Self::Anchor(anchor) => json!({ "anchor": anchor.name() }),
            Self::MoveTool => json!({ "tool": "move" }),
        }
    }

    /// The id and params together, as [`commands`] returns them.
    pub fn command(self, selection: &[NodeId]) -> (&'static str, Value) {
        (self.id(), self.params(selection))
    }
}

/// The batch one committed scale runs, in order: scale the selection about
/// the anchor when the factor changes anything, remember the anchor, and hand
/// the canvas back to Move (Enter ends the tool, as in figcraft).
///
/// The factor goes through [`usable_factor`], so a factor of 1 or a bad
/// number emits no scale, only the anchor and the return to Move.
pub fn commands(
    selection: &[NodeId],
    bounds: kurbo::Rect,
    anchor: Anchor,
    factor: f64,
) -> Vec<(&'static str, Value)> {
    let mut commands = Vec::with_capacity(3);
    if let Some(factor) = usable_factor(factor) {
        commands.push(
            ScaleCommand::Scale {
                factor,
                pivot: anchor.point(bounds),
            }
            .command(selection),
        );
    }
    commands.push(ScaleCommand::Anchor(anchor).command(selection));
    commands.push(ScaleCommand::MoveTool.command(selection));
    commands
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// What one keystroke did to the open factor field.
#[derive(Clone, Debug, PartialEq)]
pub enum FactorKey {
    /// The field took the key and is still open.
    Continue,
    /// The key is not the field's: the surface may answer it.
    Ignored,
    /// Enter: the field closed, with the text as typed.
    Commit(String),
    /// Escape: the field closed, and nothing is to be scaled.
    Cancel,
}

/// The panel's own state: presentation only, never in the document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScalePanelState {
    /// The factor field's draft, while it is open.
    pub factor: Option<TextDraft>,
    /// The anchor the user picked in the panel, once they have.
    ///
    /// `None` shows the model's anchor. The model does not read the engine's
    /// `tool.scale_anchor` yet, so this is what makes a click visible on the
    /// next frame while the engine gets the same anchor as a command.
    pub picked: Option<Anchor>,
    /// The keyboard focus the factor field takes.
    focus: Option<FocusHandle>,
}

impl ScalePanelState {
    /// The state a panel starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the factor field is open.
    pub fn is_editing(&self) -> bool {
        self.factor.is_some()
    }

    /// The anchor the panel shows: the user's pick, else the model's.
    pub fn anchor(&self, model: &ScaleModel) -> Anchor {
        self.picked.unwrap_or(model.anchor)
    }

    /// Open the factor field over `text`, selected so the first key replaces it.
    pub fn begin_factor(&mut self, text: impl Into<String>) {
        self.factor = Some(TextDraft::selected(text));
    }

    /// Apply one keystroke to the open factor field.
    ///
    /// The buffer grammar is [`TextDraft`]'s; Enter and Escape close the field
    /// and report what they mean, because a commit is the surface's to make.
    pub fn factor_key(&mut self, key: &str) -> FactorKey {
        let outcome = match self.factor.as_mut() {
            Some(draft) => draft.handle_field_key(key),
            None => return FactorKey::Ignored,
        };
        match outcome {
            KeyOutcome::Commit => {
                let text = self
                    .factor
                    .take()
                    .map(|mut draft| draft.take())
                    .unwrap_or_default();
                FactorKey::Commit(text)
            }
            KeyOutcome::Cancel => {
                if let Some(mut draft) = self.factor.take() {
                    draft.cancel();
                }
                FactorKey::Cancel
            }
            KeyOutcome::Consumed => FactorKey::Continue,
            KeyOutcome::Ignored => FactorKey::Ignored,
        }
    }
}

/// What a surface that hosts the Scale panel must be able to do.
///
/// The panel draws and asks; the surface owns the engine and runs the
/// commands. The panel never touches the document itself, so the engine's
/// command surface stays the one operation boundary.
pub trait ScaleHost: Sized + 'static {
    /// The layers the panel's commands act on.
    ///
    /// Takes the context because a host may hold no selection itself: the
    /// Inspector reads it from the engine canvas it is attached to.
    fn scale_selection(&self, cx: &mut Context<Self>) -> Vec<NodeId>;

    /// Run one engine command. The only way the panel changes anything.
    fn run_scale_command(&mut self, id: &'static str, params: Value, cx: &mut Context<Self>);
}

/// The Scale tool's panel, as an element.
///
/// Everything it needs is passed in: the model to show, the panel's own state,
/// and the surface that runs the commands. It returns an element, so the
/// Inspector can put it where the Scale tool lives and a test can put it in a
/// window on its own.
pub fn section<T: ScaleHost>(
    model: &ScaleModel,
    state: &Rc<RefCell<ScalePanelState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let focus = focus_of(state, cx);
    let mut column = div()
        .flex()
        .flex_col()
        .gap_2()
        .w_full()
        .px(px(14.0))
        .py(px(12.0));
    column = column.child(
        div()
            .flex()
            .items_center()
            .h(px(28.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme::tokens_now().text))
            .child("Scale"),
    );
    let Some(bounds) = model.bounds.value() else {
        return column
            .child(
                div()
                    .id("scale-note")
                    .debug_selector(|| "scale-note".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child("Select a layer to scale"),
            )
            .into_any_element();
    };
    column = column.child(dimensions(bounds));
    column = column.child(factor_row(model, state, &focus, cx));
    column = column.child(anchor_row(model, state, cx));
    column.into_any_element()
}

/// The keyboard focus the factor field takes.
///
/// Made once, when the section is first drawn: a focus handle belongs to the
/// window it was made in, so a new one on every frame would lose the focus the
/// user had.
fn focus_of<T: ScaleHost>(
    state: &Rc<RefCell<ScalePanelState>>,
    cx: &mut Context<T>,
) -> FocusHandle {
    if let Some(focus) = state.borrow().focus.clone() {
        return focus;
    }
    let focus = cx.focus_handle();
    state.borrow_mut().focus = Some(focus.clone());
    focus
}

/// The selection's size: the sides a factor applies to.
fn dimensions(bounds: kurbo::Rect) -> impl IntoElement {
    let side = |label: &'static str, value: f64| {
        swiftui_rs::prelude::HStack::new()
            .spacing(4.0)
            .overflow_visible()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(label),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .child(number(value)),
            )
    };
    swiftui_rs::prelude::HStack::new()
        .spacing(12.0)
        .overflow_visible()
        .child(side("W", bounds.width()))
        .child(side("H", bounds.height()))
}

/// The factor field, with its label.
fn factor_row<T: ScaleHost>(
    model: &ScaleModel,
    state: &Rc<RefCell<ScalePanelState>>,
    focus: &FocusHandle,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let (text, open) = {
        let state = state.borrow();
        (
            state
                .factor
                .as_ref()
                .map(|draft| draft.text().to_owned())
                .unwrap_or_else(|| "1".to_owned()),
            state.factor.is_some(),
        )
    };
    let field = factor_field(model, state, focus, text, open, cx);
    swiftui_rs::prelude::HStack::new()
        .spacing(8.0)
        .overflow_visible()
        .child(
            div()
                .w(px(52.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child("Scale"),
        )
        .child(field)
}

/// The one field Enter commits: a factor, typed over the shown `1`.
///
/// Open, it is gpui-component's Input: typing writes the draft, Enter runs the
/// batch [`commands`] describes, and Escape gives the factor up and hands the
/// canvas back to Move, as figcraft's field does. Closed, it stays the row's
/// click target that opens the draft.
fn factor_field<T: ScaleHost>(
    model: &ScaleModel,
    state: &Rc<RefCell<ScalePanelState>>,
    focus: &FocusHandle,
    text: String,
    open: bool,
    cx: &mut Context<T>,
) -> AnyElement {
    let model = *model;
    if open {
        let (typed, entered, escaped) = (Rc::clone(state), Rc::clone(state), Rc::clone(state));
        let committed = Rc::clone(state);
        return ui::text_field(
            "scale-factor",
            &text,
            "1",
            move |_: &mut T, text, cx| {
                if let Some(draft) = typed.borrow_mut().factor.as_mut() {
                    draft.set_text(text);
                }
                cx.notify();
            },
            cx,
        )
        .on_enter(move |host: &mut T, cx| {
            let outcome = entered.borrow_mut().factor_key("enter");
            if let FactorKey::Commit(text) = outcome {
                commit_factor(host, model, &committed, &text, cx);
            }
            cx.notify();
        })
        .on_escape(move |host: &mut T, cx| {
            let outcome = escaped.borrow_mut().factor_key("escape");
            if outcome == FactorKey::Cancel {
                let (id, params) = ScaleCommand::MoveTool.command(&host.scale_selection(cx));
                host.run_scale_command(id, params, cx);
            }
            cx.notify();
        })
        .autofocus()
        .into_any_element();
    }
    let click_state = Rc::clone(state);
    let key_state = Rc::clone(state);
    let click_focus = focus.clone();
    let key_focus = focus.clone();
    div()
        .id("scale-factor")
        .debug_selector(|| "scale-factor".to_owned())
        .flex_1()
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
        .text_size(px(11.0))
        .text_color(rgb(if open {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_secondary
        }))
        .cursor_text()
        .track_focus(&key_focus)
        .child(text)
        .on_click(cx.listener(move |_host, _event, window, cx| {
            {
                let mut state = click_state.borrow_mut();
                if state.factor.is_none() {
                    state.begin_factor("1");
                }
            }
            click_focus.focus(window, cx);
            cx.notify();
        }))
        .on_key_down(cx.listener(move |host, event: &KeyDownEvent, _window, cx| {
            on_factor_key(host, model, &key_state, event, cx);
        }))
        .into_any_element()
}

/// One keystroke in the factor field: the draft's grammar, then its meaning.
///
/// Enter runs the batch [`commands`] describes. Escape gives the factor up and
/// hands the canvas back to Move, as figcraft's field does.
fn on_factor_key<T: ScaleHost>(
    host: &mut T,
    model: ScaleModel,
    state: &Rc<RefCell<ScalePanelState>>,
    event: &KeyDownEvent,
    cx: &mut Context<T>,
) {
    let keystroke = &event.keystroke;
    if keystroke.modifiers.control || keystroke.modifiers.platform || keystroke.modifiers.alt {
        return;
    }
    let outcome = state.borrow_mut().factor_key(keystroke.key.as_str());
    match outcome {
        FactorKey::Continue => {
            cx.notify();
            cx.stop_propagation();
        }
        FactorKey::Ignored => {}
        FactorKey::Commit(text) => {
            commit_factor(host, model, state, &text, cx);
            cx.stop_propagation();
        }
        FactorKey::Cancel => {
            let (id, params) = ScaleCommand::MoveTool.command(&host.scale_selection(cx));
            host.run_scale_command(id, params, cx);
            cx.stop_propagation();
        }
    }
}

/// Run the batch Enter commits: the scale about the anchor, the anchor, Move.
///
/// A factor that does not parse is handed on as not-a-number, which
/// [`commands`] treats like 1: no scale, but the anchor and the return to Move
/// still run, because Enter ends the tool whatever the field held.
fn commit_factor<T: ScaleHost>(
    host: &mut T,
    model: ScaleModel,
    state: &Rc<RefCell<ScalePanelState>>,
    text: &str,
    cx: &mut Context<T>,
) {
    let Some(bounds) = model.bounds.value() else {
        return;
    };
    let factor = text.trim().parse::<f64>().unwrap_or(f64::NAN);
    let anchor = state.borrow().anchor(&model);
    let selection = host.scale_selection(cx);
    for (id, params) in commands(&selection, bounds, anchor, factor) {
        host.run_scale_command(id, params, cx);
    }
}

/// The anchor grid, with its label.
fn anchor_row<T: ScaleHost>(
    model: &ScaleModel,
    state: &Rc<RefCell<ScalePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    swiftui_rs::prelude::HStack::new()
        .spacing(8.0)
        .overflow_visible()
        .child(
            div()
                .w(px(52.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child("Anchor"),
        )
        .child(anchor_grid(model, state, cx))
}

/// The 3 × 3 grid of anchor points; the chosen one is filled.
fn anchor_grid<T: ScaleHost>(
    model: &ScaleModel,
    state: &Rc<RefCell<ScalePanelState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let chosen = state.borrow().anchor(model);
    let mut grid = swiftui_rs::prelude::VStack::new().spacing(2.0).stretch();
    for row in 0..3 {
        let mut cells = div().flex().gap(px(2.0));
        for column in 0..3 {
            let anchor = Anchor::ALL[row * 3 + column];
            let on = anchor == chosen;
            let shared = Rc::clone(state);
            cells = cells.child(
                div()
                    .id(SharedString::from(format!(
                        "scale-anchor-{}",
                        anchor.name()
                    )))
                    .debug_selector(move || format!("scale-anchor-{}", anchor.name()))
                    .w(px(16.0))
                    .h(px(16.0))
                    .rounded_sm()
                    .bg(rgb(if on {
                        theme::tokens_now().accent
                    } else {
                        theme::tokens_now().hover
                    }))
                    .cursor_pointer()
                    .hover(move |style| {
                        style.bg(rgb(if on {
                            theme::tokens_now().accent
                        } else {
                            theme::tokens_now().border
                        }))
                    })
                    .on_click(cx.listener(move |host, _event, _window, cx| {
                        shared.borrow_mut().picked = Some(anchor);
                        let (id, params) =
                            ScaleCommand::Anchor(anchor).command(&host.scale_selection(cx));
                        host.run_scale_command(id, params, cx);
                        cx.notify();
                    })),
            );
        }
        grid = grid.child(cells);
    }
    div()
        .p(px(4.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .child(grid)
}

/// A length as the panel shows it: two decimals at most, and no decimal point
/// when the value is whole.
fn number(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if (rounded - rounded.round()).abs() < 1e-9 {
        format!("{}", rounded.round() as i64)
    } else {
        format!("{rounded}")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;

    /// A document with one `30 x 40` rectangle at `(10, 20)`.
    fn rect_doc() -> (Document, NodeId) {
        let mut doc = Document::new("scale-test");
        let page = doc.first_page().expect("a new document has a page");
        let id = doc
            .create(page, NodeKind::Rectangle, "Rect", 10.0, 20.0, 30.0, 40.0)
            .expect("a rectangle can be created on a page");
        (doc, id)
    }

    #[test]
    fn anchor_names_are_the_engines_in_reading_order() {
        let names: Vec<_> = Anchor::ALL.iter().map(|a| a.name()).collect();
        assert_eq!(
            names,
            ["tl", "t", "tr", "l", "c", "r", "bl", "b", "br"],
            "the engine's spelling, row by row"
        );
        assert_eq!(Anchor::default(), Anchor::C, "centre is the engine default");
    }

    #[test]
    fn anchor_points_split_the_bounds() {
        let b = kurbo::Rect::new(0.0, 0.0, 100.0, 50.0);
        assert_eq!(Anchor::Tl.point(b), (0.0, 0.0));
        assert_eq!(Anchor::T.point(b), (50.0, 0.0));
        assert_eq!(Anchor::L.point(b), (0.0, 25.0));
        assert_eq!(Anchor::C.point(b), (50.0, 25.0));
        assert_eq!(Anchor::Br.point(b), (100.0, 50.0));
        assert_eq!(Anchor::B.point(b), (50.0, 50.0));
    }

    #[test]
    fn usable_factor_rejects_what_would_do_nothing() {
        for bad in [f64::NAN, f64::INFINITY, 0.0, -2.0, 1.0, 1.0 + 1e-12] {
            assert_eq!(usable_factor(bad), None, "factor {bad}");
        }
        assert_eq!(usable_factor(2.0), Some(2.0));
        assert_eq!(usable_factor(0.001), Some(0.01), "clamped up");
        assert_eq!(usable_factor(1000.0), Some(100.0), "clamped down");
    }

    #[test]
    fn side_factor_never_divides_by_zero() {
        assert_eq!(side_factor(0.0, 100.0), None);
        assert_eq!(side_factor(f64::NAN, 100.0), None);
        assert_eq!(side_factor(100.0, 50.0), Some(0.5));
        assert_eq!(side_factor(100.0, 100.0), None, "no change");
        assert_eq!(side_factor(100.0, -1.0), None, "a negative target");
    }

    #[test]
    fn the_model_reads_the_selection_bounds() {
        let (doc, id) = rect_doc();
        let m = ScaleModel::read(&doc, &[id]);
        assert_eq!(
            m.bounds.value(),
            Some(kurbo::Rect::new(10.0, 20.0, 40.0, 60.0))
        );
        assert_eq!(m.anchor, Anchor::C);
        assert_eq!(
            ScaleModel::read(&doc, &[]).bounds,
            Fold::Unset,
            "nothing selected, nothing to show"
        );
    }

    #[test]
    fn commands_scale_remember_the_anchor_then_move() {
        let (doc, id) = rect_doc();
        let b = doc.bounds_of(&[id]).expect("the rectangle has bounds");
        let out = commands(&[id], b, Anchor::Br, 2.0);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].0, "transform.scale");
        assert_eq!(out[0].1["ids"], json!([id]));
        assert_eq!(out[0].1["factor"], 2.0);
        assert_eq!(out[0].1["cx"], b.x1, "the pivot is the anchor");
        assert_eq!(out[0].1["cy"], b.y1);
        assert_eq!(out[1], ("tool.scaleAnchor", json!({ "anchor": "br" })));
        assert_eq!(out[2], ("tool.set", json!({ "tool": "move" })));
    }

    #[test]
    fn a_factor_of_one_only_remembers_and_moves() {
        let (doc, id) = rect_doc();
        let b = doc.bounds_of(&[id]).expect("bounds");
        let out = commands(&[id], b, Anchor::C, 1.0);
        assert_eq!(
            out.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            ["tool.scaleAnchor", "tool.set"],
            "no scale, but Enter still ends the tool"
        );
    }

    #[test]
    fn the_factor_field_commits_or_cancels() {
        let mut s = ScalePanelState::new();
        assert_eq!(s.factor_key("2"), FactorKey::Ignored, "the field is closed");
        s.begin_factor("1");
        assert!(s.is_editing());
        assert_eq!(
            s.factor_key("2"),
            FactorKey::Continue,
            "selected, so replaced"
        );
        assert_eq!(s.factor_key("enter"), FactorKey::Commit("2".to_owned()));
        assert!(!s.is_editing());
        s.begin_factor("3");
        assert_eq!(s.factor_key("escape"), FactorKey::Cancel);
        assert!(!s.is_editing(), "cancelled fields close too");
    }

    #[test]
    fn a_picked_anchor_wins_over_the_model() {
        let model = ScaleModel {
            bounds: Fold::default(),
            anchor: Anchor::Tl,
        };
        let mut s = ScalePanelState::new();
        assert_eq!(s.anchor(&model), Anchor::Tl, "no pick, the model's anchor");
        s.picked = Some(Anchor::Br);
        assert_eq!(
            s.anchor(&model),
            Anchor::Br,
            "the pick is what the user sees"
        );
    }
}
