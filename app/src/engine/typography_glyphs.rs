//! Typography glyphs: the small glyphs and glyph rows of the Typography panel.
//!
//! Ported from figcraft's `ui-egui/src/panels/typography/glyphs.rs`, which is
//! the specification: the same glyph set, the same cells, the same labels and
//! the same empty state.
//!
//! # What this module owns
//!
//! Two things, in one file because they are one thing:
//!
//! 1. **The model.** [`LeadGlyph`] is the glyph set the spacing fields lead
//!    with; [`SmallCapsSample`] is the small-caps sample of a label, drawn from
//!    the capitals the UI font has; [`TextSegments`] is the cells of a
//!    segmented control and the one that is on; [`FeatureToggle`] is one
//!    OpenType feature row and its three states.
//! 2. **The drawing.** [`caption`], [`lead_glyph`], [`small_caps_sample`],
//!    [`text_seg`] and [`feature_row`] draw that model in GPUI.
//!
//! # The empty state
//!
//! The reference has three of them, and each one is a value rather than a
//! missing row: a control with no cells ([`TextSegments::is_empty`]), a control
//! whose styles disagree so no cell is on ([`TextSegments::active`] is `None`),
//! and a feature row whose selection disagrees ([`FeatureToggle::on`] is
//! `None`, shown as a dash). An empty sample is empty too: nothing to draw.

#![allow(dead_code)] // The Typography panel mounts these in the next slice.

use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, Div, IntoElement, SharedString};

use crate::theme;

/// The callback a glyph row runs when it is clicked.
type GlyphAction<T> = Rc<dyn Fn(usize, &mut T, &mut Context<T>)>;
/// The callback a glyph toggle runs when it is switched.
type GlyphToggle<T> = Rc<dyn Fn(bool, &mut T, &mut Context<T>)>;

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// The glyph before a typography field's value.
///
/// figcraft draws each one by hand: a line above and below an A for the line
/// height, a line either side for the letter spacing, and four lines for the
/// paragraph spacing. The set is closed, so a field cannot lead with a glyph
/// nobody drew.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeadGlyph {
    /// A line above and below an A.
    LineHeight,
    /// A line either side of an A.
    LetterSpacing,
    /// Four lines, evenly spaced.
    ParagraphSpacing,
}

impl LeadGlyph {
    /// Every glyph, in the order the fields appear.
    pub const ALL: [LeadGlyph; 3] = [
        Self::LineHeight,
        Self::LetterSpacing,
        Self::ParagraphSpacing,
    ];

    /// The field the glyph leads, in figcraft's words.
    pub fn label(self) -> &'static str {
        match self {
            Self::LineHeight => "Line height",
            Self::LetterSpacing => "Letter spacing",
            Self::ParagraphSpacing => "Paragraph spacing",
        }
    }

    /// The element id the drawn glyph carries, for a test to find it.
    pub fn id(self) -> &'static str {
        match self {
            Self::LineHeight => "glyph-lead-line-height",
            Self::LetterSpacing => "glyph-lead-letter-spacing",
            Self::ParagraphSpacing => "glyph-lead-paragraph-spacing",
        }
    }
}

/// The capital a small-capital letter stands for (the ones a sample uses),
/// else the letter.
///
/// The sample is drawn from ordinary capitals because the small-capital letters
/// (`ɢ`, U+0262) are missing from many UI fonts, where they show as a box.
pub fn small_capital_to_capital(c: char) -> char {
    match c {
        'ɢ' => 'G',
        'ʜ' => 'H',
        'ɪ' => 'I',
        'ʟ' => 'L',
        'ɴ' => 'N',
        'ʀ' => 'R',
        'ʏ' => 'Y',
        c => c,
    }
}

/// The small-caps sample of a label: a capital, then its other letters as
/// smaller capitals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmallCapsSample {
    /// The letter drawn at full size.
    first: Option<char>,
    /// The other letters, as capitals drawn smaller.
    rest: String,
}

impl SmallCapsSample {
    /// The sample of `label`.
    pub fn new(label: &str) -> Self {
        let mut chars = label.chars();
        let first = chars.next();
        let rest = chars
            .map(small_capital_to_capital)
            .collect::<String>()
            .to_uppercase();
        Self { first, rest }
    }

    /// The capital drawn at full size, if the label has one.
    pub fn first(&self) -> Option<char> {
        self.first
    }

    /// The other letters, as smaller capitals.
    pub fn rest(&self) -> &str {
        &self.rest
    }

    /// The whole sample as text: what the font has to draw for it.
    pub fn text(&self) -> String {
        let mut text = String::new();
        if let Some(first) = self.first {
            text.push(first);
        }
        text.push_str(&self.rest);
        text
    }

    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.first.is_none() && self.rest.is_empty()
    }
}

/// What a segmented control's cell draws on its sample.
///
/// figcraft matches on the cell's tooltip: the tip is what the cell means, and
/// two cells that mean the same thing draw the same sample.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
    /// The label, as it is.
    Plain,
    /// The label in small caps.
    SmallCaps,
    /// The label, underlined.
    Underline,
    /// The label, struck through.
    Strikethrough,
}

impl Sample {
    /// The sample the cell with `tip` draws.
    pub fn of(tip: &str) -> Self {
        match tip {
            "Small caps" => Self::SmallCaps,
            "Underline" => Self::Underline,
            "Strikethrough" => Self::Strikethrough,
            _ => Self::Plain,
        }
    }
}

/// One cell of a segmented text control: what it says, and what it means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SegmentItem {
    /// The cell's text.
    pub label: &'static str,
    /// The cell's tooltip: its English key, which also picks its sample.
    pub tip: &'static str,
}

/// The cells of a segmented text control and the one that is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSegments {
    /// The cells, in order.
    pub items: &'static [SegmentItem],
    /// The cell that is on; `None` when the styles disagree or nothing is set.
    pub active: Option<usize>,
}

impl TextSegments {
    /// The cell at `index`, if there is one.
    pub fn cell(&self, index: usize) -> Option<SegmentItem> {
        self.items.get(index).copied()
    }

    /// The cell that is on, if one is.
    pub fn active_item(&self) -> Option<SegmentItem> {
        self.active.and_then(|index| self.cell(index))
    }

    /// Whether there is nothing to draw.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// Whether the shown font has an OpenType feature.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// The font has it.
    Supported,
    /// The font does not have it.
    NotInFont,
}

impl Support {
    /// Why the feature cannot be toggled, if it cannot.
    pub fn reason(self) -> Option<&'static str> {
        match self {
            Self::Supported => None,
            Self::NotInFont => Some("Not in this font"),
        }
    }

    /// Whether the feature can be toggled.
    pub fn is_supported(self) -> bool {
        matches!(self, Self::Supported)
    }
}

/// One OpenType feature toggle row: its tag, its name, its state and whether
/// the font has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeatureToggle {
    /// The four-character OpenType tag.
    pub tag: &'static str,
    /// The feature's name.
    pub label: &'static str,
    /// Whether it is on; `None` when the selection disagrees.
    pub on: Option<bool>,
    /// Whether the shown font has it.
    pub support: Support,
}

impl FeatureToggle {
    /// Whether the feature is on.
    pub fn checked(self) -> bool {
        self.on == Some(true)
    }

    /// Whether the selection disagrees about it.
    pub fn mixed(self) -> bool {
        self.on.is_none()
    }

    /// The mark the box shows: a tick, a dash for a disagreement, or nothing.
    pub fn mark(self) -> &'static str {
        match self.on {
            Some(true) => "✓",
            Some(false) => "",
            None => "–",
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The drawing
// ═══════════════════════════════════════════════════════════════════════════

/// A run of text above the controls it labels.
pub fn caption(text: &str) -> Div {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text.to_owned())
}

/// The lead glyph, drawn: a small hand-made mark for a typography field.
///
/// The lines are boxes one pixel tall (or wide) around a centred A, so the
/// glyph keeps its shape at any text size the panel uses.
pub fn lead_glyph(glyph: LeadGlyph, color: u32) -> impl IntoElement {
    let mut mark = div()
        .id(SharedString::from(glyph.id()))
        .debug_selector(move || glyph.id().to_owned())
        .relative()
        .size(px(16.0))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(9.5))
        .text_color(rgb(color));
    let across = |width: f32| div().absolute().h(px(1.0)).w(px(width)).bg(rgb(color));
    let down = |height: f32| div().absolute().w(px(1.0)).h(px(height)).bg(rgb(color));
    mark = match glyph {
        LeadGlyph::LineHeight => mark
            .child(across(10.0).top(px(2.0)).left(px(3.0)))
            .child(across(10.0).bottom(px(2.0)).left(px(3.0)))
            .child("A"),
        LeadGlyph::LetterSpacing => mark
            .child(down(10.0).top(px(3.0)).left(px(2.0)))
            .child(down(10.0).top(px(3.0)).right(px(2.0)))
            .child("A"),
        LeadGlyph::ParagraphSpacing => {
            // Four lines, evenly spaced around the centre.
            let mut mark = mark;
            for top in [2.5, 5.0, 10.0, 12.5] {
                mark = mark.child(across(10.0).top(px(top)).left(px(3.0)));
            }
            mark
        }
    };
    mark
}

/// The small-caps sample, drawn: the capital at full size, the rest smaller.
pub fn small_caps_sample(sample: &SmallCapsSample, color: u32) -> impl IntoElement {
    let mut row = div()
        .id(SharedString::from("glyph-small-caps"))
        .debug_selector(|| "glyph-small-caps".to_owned())
        .flex()
        .items_end()
        .text_color(rgb(color));
    if let Some(first) = sample.first() {
        row = row.child(div().text_size(px(11.5)).child(first.to_string()));
    }
    if !sample.rest().is_empty() {
        row = row.child(div().text_size(px(8.5)).child(sample.rest().to_owned()));
    }
    row
}

/// The sample a cell draws: its label, in small caps or with the decoration its
/// tip names.
fn cell_sample(item: SegmentItem, color: u32) -> AnyElement {
    match Sample::of(item.tip) {
        Sample::Plain => div().child(item.label).into_any_element(),
        Sample::SmallCaps => {
            small_caps_sample(&SmallCapsSample::new(item.label), color).into_any_element()
        }
        Sample::Underline => div().underline().child(item.label).into_any_element(),
        Sample::Strikethrough => div().line_through().child(item.label).into_any_element(),
    }
}

/// A segmented control with short text labels (decoration, case, list…).
///
/// Each cell draws its sample; the cell that is on wears the accent, and no
/// cell wears it when the styles disagree ([`TextSegments::active`] is `None`)
/// or there are no cells at all. `action` runs with the index of the cell that
/// is clicked.
pub fn text_seg<T: 'static>(
    salt: &'static str,
    segments: TextSegments,
    action: impl Fn(usize, &mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let action: GlyphAction<T> = Rc::new(action);
    let mut row = div()
        .id(SharedString::from(format!("{salt}-seg")))
        .debug_selector(move || format!("{salt}-seg"))
        .flex()
        .items_center()
        .gap_1();
    for (index, item) in segments.items.iter().enumerate() {
        let active = segments.active == Some(index);
        let color = if active {
            theme::tokens_now().accent
        } else {
            theme::tokens_now().text_secondary
        };
        let cell = div()
            .id(SharedString::from(format!("{salt}-{index}")))
            .debug_selector(move || format!("{salt}-{index}"))
            .flex()
            .items_center()
            .justify_center()
            .py(px(7.0))
            .px(px(8.0))
            .rounded_sm()
            .bg(rgb(if active {
                theme::tokens_now().selected_row
            } else {
                theme::tokens_now().bg
            }))
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
            .text_xs()
            .text_color(rgb(color))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .child(cell_sample(*item, color));
        let action = Rc::clone(&action);
        row = row.child(cell.on_click(cx.listener(
            move |host: &mut T, _: &gpui::ClickEvent, _, cx: &mut Context<T>| {
                action(index, host, cx);
            },
        )));
    }
    row
}

/// One OpenType feature toggle row: a tri-state box, the feature's name and
/// its tag.
///
/// A font without the feature shows its name dimmed; `action` runs with the
/// state the click asks for: the opposite of the mark, or on when the selection
/// disagrees.
pub fn feature_row<T: 'static>(
    feature: FeatureToggle,
    action: impl Fn(bool, &mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let color = if feature.support.is_supported() {
        theme::tokens_now().text_secondary
    } else {
        theme::tokens_now().text_tertiary
    };
    let action: GlyphToggle<T> = Rc::new(action);
    let next = !feature.checked();
    div()
        .id(SharedString::from(format!("glyph-feature-{}", feature.tag)))
        .debug_selector(move || format!("glyph-feature-{}", feature.tag))
        .flex()
        .items_center()
        .gap_2()
        .py(px(3.0))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(
            div()
                .size(px(14.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(theme::tokens_now().border))
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text))
                .child(feature.mark()),
        )
        .child(
            div()
                .flex_1()
                .text_xs()
                .text_color(rgb(color))
                .child(feature.label),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(feature.tag),
        )
        .on_click(cx.listener(
            move |host: &mut T, _: &gpui::ClickEvent, _, cx: &mut Context<T>| {
                action(next, host, cx);
            },
        ))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    const ITEMS: [SegmentItem; 3] = [
        SegmentItem {
            label: "None",
            tip: "None",
        },
        SegmentItem {
            label: "UPPER",
            tip: "Upper case",
        },
        SegmentItem {
            label: "Title",
            tip: "Title case",
        },
    ];

    #[test]
    fn each_lead_glyph_names_its_field_once() {
        let labels: Vec<_> = LeadGlyph::ALL.iter().map(|g| g.label()).collect();
        assert_eq!(
            labels,
            ["Line height", "Letter spacing", "Paragraph spacing"]
        );
        let ids: Vec<_> = LeadGlyph::ALL.iter().map(|g| g.id()).collect();
        assert_eq!(ids.len(), 3, "one element id per glyph");
        for (i, id) in ids.iter().enumerate() {
            assert!(!ids[..i].contains(id), "duplicate id {id}");
        }
    }

    #[test]
    fn small_capitals_map_back_to_the_capitals_they_stand_for() {
        assert_eq!(small_capital_to_capital('ɢ'), 'G');
        assert_eq!(small_capital_to_capital('ʜ'), 'H');
        assert_eq!(
            small_capital_to_capital('x'),
            'x',
            "anything else is itself"
        );
    }

    #[test]
    fn a_small_caps_sample_is_a_capital_then_smaller_capitals() {
        let s = SmallCapsSample::new("Grip");
        assert_eq!(s.first(), Some('G'));
        assert_eq!(s.rest(), "RIP");
        assert_eq!(s.text(), "GRIP");
        assert!(!s.is_empty());
        assert!(SmallCapsSample::new("").is_empty(), "nothing to draw");
    }

    #[test]
    fn a_cell_samples_what_its_tip_means() {
        assert_eq!(Sample::of("Small caps"), Sample::SmallCaps);
        assert_eq!(Sample::of("Underline"), Sample::Underline);
        assert_eq!(Sample::of("Strikethrough"), Sample::Strikethrough);
        assert_eq!(Sample::of("Title case"), Sample::Plain);
    }

    #[test]
    fn segments_find_the_cell_that_is_on() {
        let all = TextSegments {
            items: &ITEMS,
            active: Some(1),
        };
        assert_eq!(all.cell(1), Some(ITEMS[1]));
        assert_eq!(all.active_item(), Some(ITEMS[1]));
        assert_eq!(all.cell(9), None);
        assert!(!all.is_empty());
        let none = TextSegments {
            items: &ITEMS,
            active: None,
        };
        assert_eq!(
            none.active_item(),
            None,
            "a disagreement has no active cell"
        );
        let empty = TextSegments {
            items: &[],
            active: None,
        };
        assert!(empty.is_empty());
    }

    #[test]
    fn a_feature_box_is_ticked_dashed_or_empty() {
        let row = |on| FeatureToggle {
            tag: "liga",
            label: "Standard ligatures",
            on,
            support: Support::Supported,
        };
        assert_eq!(row(Some(true)).mark(), "✓");
        assert!(row(Some(true)).checked());
        assert!(!row(Some(true)).mixed());
        assert_eq!(row(Some(false)).mark(), "", "off is an empty box");
        assert_eq!(row(None).mark(), "–", "mixed is a dash");
        assert!(row(None).mixed(), "the selection disagrees");

        assert_eq!(Support::Supported.reason(), None);
        assert!(Support::Supported.is_supported());
        assert_eq!(Support::NotInFont.reason(), Some("Not in this font"));
        assert!(!Support::NotInFont.is_supported());
    }
}
