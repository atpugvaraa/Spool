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
