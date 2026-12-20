//! The colour picker: figcraft's colour popover, ported to GPUI.
//!
//! # What this module owns
//!
//! Two things, in one file because they are one thing:
//!
//! 1. **The model.** [`ColorPickerModel`] reads the engine's [`Document`] and
//!    turns the selection's colour into what the panel shows, and
//!    [`color_command`] turns a change into the engine's own command.
//! 2. **The panel.** [`panel`] draws that model and asks the engine for the
//!    changes the user makes.
//!
//! # The reference
//!
//! figcraft's `crates/ui-egui/src/colorpicker.rs` is the specification: the
//! same square, the same hue and alpha sliders, the same colour models
//! (Hex, RGB, HSL, HSB, CSS), the same alpha field, the same document colours
//! and the same recent colours, the same labels and the same defaults. Where
//! figcraft's picker is a popover floating over a canvas, Spool's is a block
//! inside the Inspector's Appearance section, opened from the same swatch the
//! Inspector already draws.
//!
//! # The colour is the engine's
//!
//! A colour here is [`figcraft_doc::color::Color`] — the engine's own colour,
//! with its alpha — and the panel speaks the engine's spellings: `#RRGGBB`
//! for an opaque colour, `#RRGGBBAA` for one with an alpha. The prop names
//! (`fill`, `stroke`, `textFills`) are the engine's too, and they are checked
//! against the engine's own key list in the tests, so a spelling that drifts
//! is a failing test rather than a silent no-op.
//!
//! # Three states, folded one property at a time
//!
//! A colour of a *selection* is one of three things: a value every selected
//! layer agrees on, agreement that nobody set it, or the absence of
//! agreement. [`Fold`] is that fold, and the fold is per property:
//! "Mixed" says the layers disagree about the colour, and the layers still
//! agree about everything else the picker shows.
//!
//! # The alpha, and what the source can carry
//!
//! The engine's colour has an alpha and the engine's `fill` prop carries it
//! (`#RRGGBBAA`), so the picker reads it, shows it and keeps it when the
//! colour changes. Spool's *authored source* cannot write a fill's
//! transparency back yet: the save path writes `background-color: #rrggbb`
//! and drops the alpha, so an alpha set here does not survive a save. The
//! picker says so, in words, whenever the alpha is not opaque — and points at
//! the Inspector's **Opacity** row, which the source *can* carry. See
//! `docs/06-ui-parity.md` §7: a panel shows the value and says why it cannot
//! be written back, rather than inventing a spelling the source has not got.
//!
//! # The image paint
//!
//! An image is a paint, not a colour, so the picker reads one through the
//! paint's own list: [`ImageTarget`] is the image paint the selection agrees
//! on (its list and index, the paint itself, the image's colour profile and
//! the presets saved in the file), and `image` is `None` when the selection
//! disagrees about it or the paint is not an image.
//!
//! # What is not here, and why
//!
//! figcraft's picker is a *paint* picker: it switches a paint between solid,
//! gradients, images and patterns, edits a paint's blend mode, and draws the
//! image's own controls (its scale mode, rotation, presets and adjustment
//! sliders, under the video fill's row). Spool's picker edits a solid paint's
//! colour and reads an image paint's model; the image controls, the video
//! row, the paint-kind row, the blend row, the gradient stop bar and the
//! pattern controls are still not here, and not in the Inspector either. The
//! Appearance section's Fill and Stroke rows are solid colours, and a paint's
//! kind is a different property with a different row.
//!
//! A colour variable's value in one mode is a target too
//! ([`ColorTarget::Variable`], written with `variable.set`): the Variables
//! table opens the picker for it. The other things figcraft's picker opens for
//! are things Spool's Inspector has no row for: the page's background
//! (`page.setBackground`), one paint of a colour style (`style.update`), a
//! character range of a text layer being edited (`text.style`) and a plugin's
//! own colour field. The engine has all of those commands; they are a
//! *target*, and Spool's Inspector edits a selection's own paint.
//!
//! The eyedropper is not here either: figcraft's picker offers a button that
//! runs `edit.pickColor`, which hands the screen to the engine's own picker
//! tool. Spool has no such surface yet, and a button that runs a command
//! nothing answers is a button that lies.

use figcraft_doc::color::{
    BlendMode, ColorProfile, ColorStop, Gradient, GradientKind, Hsb, Hsl, ImageFilters, ImagePaint,
    ImageScaleMode, Paint, PaintKind, PatternAlign, PatternPaint, PatternTile,
};
use figcraft_doc::{Document, Node, NodeId, NodeKind, VariableValue};
use gpui::{
    canvas, checkerboard, div, linear_color_stop, linear_gradient, point, prelude::*, px, rgb,
    rgba, size, AnyElement, Bounds, Context, Corners, Edges, Hsla, MouseButton, PaintQuad, Pixels,
    Point, SharedString, Window,
};
use serde_json::Value as JsonValue;
use std::cell::RefCell;
use std::rc::Rc;

use super::panel_menu::{blend_menu, MenuCommand, MenuEntry, MenuSelection};
use super::panel_paints::PaintSlot;
use crate::inspector::draft::{KeyOutcome, TextDraft};
use crate::inspector::fold::Fold;
use crate::theme;

/// The engine's colour: non-premultiplied sRGB with an alpha.
///
/// The colour the panel shows, edits and writes is this one, not a colour of
/// the panel's own: the engine's `fill`, `stroke` and `textFills` props all
/// speak it.
pub use figcraft_doc::color::Color as EngineColor;

// ═══════════════════════════════════════════════════════════════════════════
// The words
// ═══════════════════════════════════════════════════════════════════════════

/// The word for a property the selected layers disagree about.
pub const MIXED: &str = "Mixed";

/// The word for a property nobody has set.
///
/// figcraft's word, not Spool's: a paint nobody filled is "None" in the
/// Inspector, but a value the engine's model does not have is "Not set".
pub const NOT_SET: &str = "Not set";

/// Why a fill's alpha cannot be saved.
///
/// Said out loud rather than hidden: the value is real, it is shown, and the
/// user is told the one thing they cannot do with it. The Inspector's
/// **Opacity** row is the answer — the source carries *that*.
pub const ALPHA_NOT_SAVED: &str = "This alpha does not survive a save: the source has no spelling for a fill's transparency yet. Opacity does.";

// ═══════════════════════════════════════════════════════════════════════════
// The property being edited
// ═══════════════════════════════════════════════════════════════════════════

/// Which paint the picker edits.
///
/// The three the Inspector's Appearance and Typography sections draw, and the
/// three the engine's `node.set` writes: a layer's fill, a layer's stroke and
/// a text layer's own colour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ColorTarget {
    /// The layer's fill.
    Fill,
    /// The layer's stroke.
    Stroke,
    /// The text's colour.
    TextColor,
    /// A variable's colour in one mode: the Variables table's picker.
    /// The page's background: the right panel's page section with nothing
    /// selected, written with `page.setBackground`.
    PageBackground,
    Variable {
        /// The variable.
        id: String,
        /// The mode whose value is edited.
        mode: String,
    },
}

impl ColorTarget {
    /// The label the Inspector's row shows.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Fill => "Fill",
            Self::Stroke => "Stroke",
            Self::TextColor => "Text colour",
            Self::Variable { .. } => "Variable",
            Self::PageBackground => "Page",
        }
    }

    /// A short stable name, used for element ids and for nothing else.
    pub fn slug(&self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Stroke => "stroke",
            Self::TextColor => "text-color",
            Self::Variable { .. } => "variable",
            Self::PageBackground => "page-background",
        }
    }

    /// The `node.set` prop this target is written with.
    ///
    /// The engine's own names, read out of the engine's prop list
    /// (`figcraft_engine::cmd::props::KEYS`) and checked against it in the
    /// tests. Never guessed.
    pub fn prop_key(&self) -> &'static str {
        match self {
            Self::Fill => "fill",
            Self::Stroke => "stroke",
            Self::TextColor => "textFills",
            // A variable is written by its own command, not node.set.
            Self::Variable { .. } => "color",
            Self::PageBackground => "color",
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The colour models
// ═══════════════════════════════════════════════════════════════════════════

/// The colour model the picker's fields show.
///
/// figcraft's five, in figcraft's order, and figcraft's default: Hex.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorModel {
    /// `RRGGBB`, the way the engine's `to_hex` spells it.
    #[default]
    Hex,
    /// Three channels, 0 to 255.
    Rgb,
    /// Hue, saturation and lightness.
    Hsl,
    /// Hue, saturation and brightness.
    Hsb,
    /// A CSS colour: hex, `rgb()`, `hsl()` or a name.
    Css,
}

impl ColorModel {
    /// Every model, in the order the menu lists them.
    pub const ALL: [ColorModel; 5] = [
        ColorModel::Hex,
        ColorModel::Rgb,
        ColorModel::Hsl,
        ColorModel::Hsb,
        ColorModel::Css,
    ];

    /// The label the menu shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::Hex => "Hex",
            Self::Rgb => "RGB",
            Self::Hsl => "HSL",
            Self::Hsb => "HSB",
            Self::Css => "CSS",
        }
    }

    /// The fields this model shows.
    ///
    /// The alpha is *not* one of them: figcraft shows the alpha field for
    /// every model except CSS, where the alpha is part of the text.
    pub fn fields(self) -> Vec<ColorField> {
        match self {
            Self::Hex => vec![ColorField::Hex],
            Self::Rgb => vec![ColorField::Red, ColorField::Green, ColorField::Blue],
            Self::Hsl => vec![
                ColorField::Hue,
                ColorField::Saturation,
                ColorField::Lightness,
            ],
            Self::Hsb => vec![
                ColorField::Hue,
                ColorField::Saturation,
                ColorField::Brightness,
            ],
            Self::Css => vec![ColorField::Css],
        }
    }

    /// Whether this model shows the alpha as its own field.
    pub fn has_alpha_field(self) -> bool {
        self != ColorModel::Css
    }
}

/// One field of the colour model row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorField {
    /// The hex text.
    Hex,
    /// The red channel, 0 to 255.
    Red,
    /// The green channel, 0 to 255.
    Green,
    /// The blue channel, 0 to 255.
    Blue,
    /// The hue, in degrees.
    Hue,
    /// The saturation, in per cent.
    Saturation,
    /// The lightness, in per cent.
    Lightness,
    /// The brightness, in per cent.
    Brightness,
    /// The CSS text.
    Css,
    /// The alpha, in per cent.
    Alpha,
}

impl ColorField {
    /// A short stable name, used for element ids and for nothing else.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Hex => "hex",
            Self::Red => "red",
            Self::Green => "green",
            Self::Blue => "blue",
            Self::Hue => "hue",
            Self::Saturation => "saturation",
            Self::Lightness => "lightness",
            Self::Brightness => "brightness",
            Self::Css => "css",
            Self::Alpha => "alpha",
        }
    }

    /// The unit the field shows, if it has one.
    pub fn suffix(self) -> &'static str {
        match self {
            Self::Saturation | Self::Lightness | Self::Brightness | Self::Alpha => "%",
            _ => "",
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The paint
// ═══════════════════════════════════════════════════════════════════════════

/// The paint the picker edits, and where it lives.
///
/// A paint is not a colour: it has a kind, an opacity, a visibility and a
/// blend mode, and editing any of them means replacing it in its list. The
/// picker keeps the whole paint so a change writes back everything the engine
/// held around the one field it changed.
#[derive(Clone, Debug, PartialEq)]
pub struct PaintTarget {
    /// The paint list it lives in.
    pub slot: PaintSlot,
    /// Its index in that list.
    pub index: usize,
    /// The paint itself.
    pub paint: Paint,
}

impl PaintTarget {
    /// The image, when the paint is one.
    pub fn image(&self) -> Option<&ImagePaint> {
        match &self.paint.kind {
            PaintKind::Image(image) => Some(image),
            _ => None,
        }
    }
}

/// The image paint's own settings, when the paint the picker edits is one.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageTarget {
    /// The name of the image's own colour profile: `None` when unknown (read
    /// as sRGB), `Some("")` when it has one but it is unnamed.
    pub profile: Option<String>,
    /// The presets saved in the file, by name.
    pub presets: Vec<(String, ImageFilters)>,
}

/// The pattern paint's own settings, when the paint the picker edits is one.
#[derive(Clone, Debug, PartialEq)]
pub struct PatternTarget {
    /// The layers a pattern can tile.
    ///
    /// The page's top-level layers and the file's components, but not the
    /// painted layer, what it contains or what contains it: a pattern of
    /// itself would never finish.
    pub sources: Vec<(NodeId, String)>,
}

/// One tab of the paint-kind row.
///
/// The reference's seven, in its order: a solid colour, the four gradients,
/// an image and a pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintKindChoice {
    /// A solid colour.
    Solid,
    /// A linear gradient.
    Linear,
    /// A radial gradient.
    Radial,
    /// An angular gradient.
    Angular,
    /// A diamond gradient.
    Diamond,
    /// An image.
    Image,
    /// A pattern.
    Pattern,
}

impl PaintKindChoice {
    /// Every tab, in the order the row shows them.
    pub const ALL: [PaintKindChoice; 7] = [
        Self::Solid,
        Self::Linear,
        Self::Radial,
        Self::Angular,
        Self::Diamond,
        Self::Image,
        Self::Pattern,
    ];

    /// The label the tab shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Linear => "Linear",
            Self::Radial => "Radial",
            Self::Angular => "Angular",
            Self::Diamond => "Diamond",
            Self::Image => "Image",
            Self::Pattern => "Pattern",
        }
    }

    /// A short stable name, used for element ids and for nothing else.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Linear => "linear",
            Self::Radial => "radial",
            Self::Angular => "angular",
            Self::Diamond => "diamond",
            Self::Image => "image",
            Self::Pattern => "pattern",
        }
    }

    /// The tab a paint's kind is shown under.
    pub fn of(paint: &Paint) -> Self {
        match &paint.kind {
            PaintKind::Solid { .. } => Self::Solid,
            PaintKind::Gradient(gradient) => match gradient.kind {
                GradientKind::Linear => Self::Linear,
                GradientKind::Radial => Self::Radial,
                GradientKind::Angular => Self::Angular,
                GradientKind::Diamond => Self::Diamond,
            },
            PaintKind::Image(_) => Self::Image,
            PaintKind::Pattern(_) => Self::Pattern,
        }
    }

    /// The kind this tab makes of `paint`, keeping what it can.
    ///
    /// A solid takes the paint's own colour, opaque. A gradient keeps the
    /// stops of the gradient it replaces and takes the paint's colour for its
    /// own when it was not one. Every kind keeps the paint's opacity, its
    /// visibility and its blend mode, because only the kind changes.
    ///
    /// `None` when the tab needs something the picker has not got a row for:
    /// an image needs a file, and a pattern needs a layer to tile.
    pub fn switched(self, paint: &Paint) -> Option<PaintKind> {
        let base = paint.preview_color();
        Some(match self {
            Self::Solid => PaintKind::Solid {
                color: base.with_alpha(1.0),
            },
            Self::Linear | Self::Radial | Self::Angular | Self::Diamond => {
                let kind = match self {
                    Self::Radial => GradientKind::Radial,
                    Self::Angular => GradientKind::Angular,
                    Self::Diamond => GradientKind::Diamond,
                    _ => GradientKind::Linear,
                };
                let mut gradient = Gradient::default_for(kind, base);
                if let PaintKind::Gradient(current) = &paint.kind {
                    gradient.stops = current.stops.clone();
                }
                PaintKind::Gradient(gradient)
            }
            Self::Image | Self::Pattern => return None,
        })
    }

    /// Why the tab cannot be chosen, when it cannot.
    pub fn unavailable(self) -> Option<&'static str> {
        match self {
            Self::Image => Some("needs a file"),
            Self::Pattern => Some("needs a source"),
            _ => None,
        }
    }
}

/// One of an image's adjustments.
///
/// The seven the reference's sliders edit, all `-1..=1` with 0 unchanged. The
/// contrast is the one that needs converting: a paint from a binary format
/// stores 30 percent of the panel's value, so the field reads and writes it
/// through the engine's own conversion rather than showing a stored number as
/// if it were the slider's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFilter {
    /// How bright the image is.
    Exposure,
    /// How far its lights and darks are from the middle.
    Contrast,
    /// How strong its colours are.
    Saturation,
    /// How warm or cool it is.
    Temperature,
    /// How green or magenta it is.
    Tint,
    /// How much its bright parts move.
    Highlights,
    /// How much its dark parts move.
    Shadows,
}

impl ImageFilter {
    /// Every adjustment, in the order the reference lists them.
    pub const ALL: [ImageFilter; 7] = [
        Self::Exposure,
        Self::Contrast,
        Self::Saturation,
        Self::Temperature,
        Self::Tint,
        Self::Highlights,
        Self::Shadows,
    ];

    /// The label the row shows.
    pub fn label(self) -> &'static str {
        match self {
            Self::Exposure => "Exposure",
            Self::Contrast => "Contrast",
            Self::Saturation => "Saturation",
            Self::Temperature => "Temperature",
            Self::Tint => "Tint",
            Self::Highlights => "Highlights",
            Self::Shadows => "Shadows",
        }
    }

    /// A short stable name, used for element ids and for nothing else.
    pub fn slug(self) -> &'static str {
        match self {
            Self::Exposure => "exposure",
            Self::Contrast => "contrast",
            Self::Saturation => "saturation",
            Self::Temperature => "temperature",
            Self::Tint => "tint",
            Self::Highlights => "highlights",
            Self::Shadows => "shadows",
        }
    }

    /// The adjustment as the panel shows it, in the panel's units.
    pub fn value(self, filters: ImageFilters) -> f32 {
        match self {
            Self::Exposure => filters.exposure,
            Self::Contrast => filters.panel_contrast(),
            Self::Saturation => filters.saturation,
            Self::Temperature => filters.temperature,
            Self::Tint => filters.tint,
            Self::Highlights => filters.highlights,
            Self::Shadows => filters.shadows,
        }
    }

    /// Set the adjustment from the panel's value, in the paint's own units.
    pub fn set(self, filters: &mut ImageFilters, value: f32) {
        let value = value.clamp(-1.0, 1.0);
        match self {
            Self::Exposure => filters.exposure = value,
            Self::Contrast => filters.contrast = filters.model.from_panel_contrast(value),
            Self::Saturation => filters.saturation = value,
            Self::Temperature => filters.temperature = value,
            Self::Tint => filters.tint = value,
            Self::Highlights => filters.highlights = value,
            Self::Shadows => filters.shadows = value,
        }
    }
}

/// Which menu of the paint's controls is open.
///
/// One at a time, like the model menu: two open menus would be two lists over
/// the same picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageMenu {
    /// The image's scale mode menu.
    Scale,
    /// The image's adjustment presets menu.
    Presets,
    /// The pattern's source menu.
    Source,
    /// The pattern's tile type menu.
    Tile,
    /// The pattern's alignment menu.
    Align,
}

/// A preset name being typed.
///
/// A buffer, not a saved preset: the name becomes real only when Enter (or the
/// Save button) asks the engine for it, as one `image.savePreset`. The
/// adjustments the preset will hold are taken when the draft opens, so the
/// name and the filters it names cannot disagree.
#[derive(Clone, Debug, PartialEq)]
pub struct PresetDraft {
    /// The text as typed.
    pub text: String,
    /// Whether the text is selected, so the next keystroke replaces it.
    pub select_all: bool,
    /// The adjustments the preset will hold.
    pub filters: ImageFilters,
}

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// The colour of a selection, as the picker shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorPickerModel {
    /// The property being edited.
    pub target: ColorTarget,
    /// The layers a change applies to.
    pub ids: Vec<NodeId>,
    /// The colour, across the selection.
    pub color: Fold<EngineColor>,
    /// The first colour the selection has, even when the selection disagrees.
    ///
    /// What the square and the sliders draw when there is no agreed colour:
    /// the panel has to draw *something*, and this is a colour the selection
    /// really has.
    pub representative: Option<EngineColor>,
    /// The colour the square and the sliders are working on.
    ///
    /// The agreed colour, else the representative, else the engine's own
    /// default shape colour — a shape nobody filled is still drawn in the
    /// colour the engine gives it.
    pub working: EngineColor,
    /// The colours used on the page, most used first.
    pub page_colors: Vec<EngineColor>,
    /// The colours used recently, most recent first.
    pub recent: Vec<EngineColor>,
    /// Whether the colour is outside the sRGB gamut.
    pub outside_srgb: bool,
    /// The paint the selection agrees on, when the picker edits one.
    ///
    /// `None` when there is no layer to read, or the layers disagree about
    /// their topmost paint: there is no one paint to edit then.
    pub paint: Option<PaintTarget>,
    /// The image paint's own settings, when that paint is an image.
    pub image: Option<ImageTarget>,
    /// The pattern paint's own settings, when the picker has a paint to tile.
    pub pattern: Option<PatternTarget>,
}

impl ColorPickerModel {
    /// The colour of a selection, as the picker shows it.
    ///
    /// A layer the document does not hold is skipped rather than shown as an
    /// empty one, and a selection with no layers at all has no colour.
    pub fn read(
        doc: &Document,
        selection: &[NodeId],
        target: ColorTarget,
        page: Option<NodeId>,
        recent: &[EngineColor],
    ) -> Self {
        let readings: Vec<Option<EngineColor>> = match &target {
            // A variable's colour is the document's, resolved in its own mode.
            ColorTarget::Variable { id, mode } => {
                let variable = doc
                    .variables
                    .variables
                    .iter()
                    .find(|variable| variable.id == *id);
                let value = variable.and_then(|variable| {
                    let modes = std::collections::BTreeMap::from([(
                        variable.collection.clone(),
                        mode.clone(),
                    )]);
                    doc.variables.resolve(&variable.id, &modes)
                });
                vec![match value {
                    Some(VariableValue::Color(color)) => Some(color),
                    _ => None,
                }]
            }
            // The page's background, from the page the picker was opened on.
            ColorTarget::PageBackground => {
                vec![page.and_then(|page| match doc.node(page).map(|n| &n.kind) {
                    Some(figcraft_doc::NodeKind::Page { background, .. }) => Some(*background),
                    _ => None,
                })]
            }
            _ => selection
                .iter()
                .filter_map(|id| doc.node(*id))
                .map(|node| color_of(node, &target))
                .collect(),
        };
        let color = Fold::from_iter(readings.iter().copied());
        let representative = readings.iter().copied().flatten().next();
        let working = color
            .value()
            .or(representative)
            .unwrap_or(EngineColor::DEFAULT_SHAPE);
        let page_colors = page
            .map(|page| {
                figcraft_engine::cmd::styles::document_colors(doc, page)
                    .into_iter()
                    .take(21)
                    .map(|(color, _)| color)
                    .collect()
            })
            .unwrap_or_default();
        let outside_srgb = doc
            .color_profile
            .conversion_to(ColorProfile::Srgb)
            .clips(working);
        let (paint, image) = paint_target(doc, selection, &target);
        // A pattern needs layers to tile; they are read whether the paint is
        // one already or not, so its tab can switch to it.
        let pattern = paint.as_ref().map(|_| PatternTarget {
            sources: pattern_sources(doc, selection, page),
        });
        Self {
            target,
            ids: selection.to_vec(),
            color,
            representative,
            working,
            page_colors,
            recent: recent.to_vec(),
            outside_srgb,
            paint,
            image,
            pattern,
        }
    }

    /// Whether the colour the picker is working on is not opaque.
    ///
    /// The alpha a fill carries does not survive a save, so the picker says
    /// so whenever there is one.
    pub fn alpha_is_not_opaque(&self) -> bool {
        self.working.a < 1.0
    }
}

/// The colour a node's paint is painted with.
///
/// The topmost *visible* paint, the way the layer looks: a hidden paint is
/// not drawn, and a paint above a solid one covers it. A paint that is not a
/// solid colour has no colour, so the picker shows nothing rather than a
/// colour from under it.
fn color_of(node: &Node, target: &ColorTarget) -> Option<EngineColor> {
    match target {
        ColorTarget::Fill => top_color(&node.fills),
        ColorTarget::Stroke => top_color(&node.strokes),
        // A text run may carry its own fills; when it does not, the text is
        // painted with the layer's own fill.
        ColorTarget::TextColor => node
            .kind
            .text()
            .and_then(|text| text.style.fills.as_ref())
            .and_then(|paints| top_color(paints))
            .or_else(|| top_color(&node.fills)),
        // A variable is no layer's paint: its colour is read from the document's variables.
        ColorTarget::Variable { .. } | ColorTarget::PageBackground => None,
    }
}

/// The colour of a list's topmost visible paint, when it is a solid one.
fn top_color(paints: &[Paint]) -> Option<EngineColor> {
    top_paint(paints).and_then(|(_, paint)| paint.solid_color())
}

/// A list's topmost visible paint and its index.
///
/// The last paint is on top: later paints stack over the earlier ones.
fn top_paint(paints: &[Paint]) -> Option<(usize, &Paint)> {
    paints
        .iter()
        .enumerate()
        .rev()
        .find(|(_, paint)| paint.visible)
}

/// The paint a selection agrees on, and the image's settings when it is one.
///
/// The reading is per layer, and it is the topmost visible paint of the list:
/// the paint the layer is actually painted with. Folding the readings means a
/// selection that disagrees about its paint (or one that has none) shows no
/// paint controls at all, rather than editing one layer's paint on top of
/// another's.
fn paint_target(
    doc: &Document,
    selection: &[NodeId],
    target: &ColorTarget,
) -> (Option<PaintTarget>, Option<ImageTarget>) {
    let slot = match target {
        ColorTarget::Fill => PaintSlot::Fill,
        ColorTarget::Stroke => PaintSlot::Stroke,
        // A text's fills and a variable's colour are not a paint list that
        // `fill.set` / `stroke.set` writes.
        ColorTarget::TextColor | ColorTarget::Variable { .. } | ColorTarget::PageBackground => {
            return (None, None)
        }
    };
    let readings = selection
        .iter()
        .filter_map(|id| doc.node(*id))
        .map(|node| top_paint(slot.paints(node)).map(|(index, paint)| (index, paint.clone())));
    let Some((index, paint)) = readings.collect::<Fold<_>>().value() else {
        return (None, None);
    };
    let target = PaintTarget { slot, index, paint };
    let image = target.image().map(|image| ImageTarget {
        profile: figcraft_render::images::profile_name(&image.image, doc.images.get(&image.image)),
        presets: doc
            .image_presets
            .iter()
            .map(|preset| (preset.name.clone(), preset.filters))
            .collect(),
    });
    (Some(target), image)
}

/// The most layers a pattern's source menu lists.
const MAX_PATTERN_SOURCES: usize = 64;

/// Layers a pattern can tile: the file's components and the current page's
/// top-level layers, but not the painted layers, what they contain or what
/// contains them.
fn pattern_sources(
    doc: &Document,
    painted: &[NodeId],
    page: Option<NodeId>,
) -> Vec<(NodeId, String)> {
    let top = page
        .and_then(|page| doc.node(page))
        .map(|page| page.children.clone())
        .unwrap_or_default();
    let components = doc
        .nodes()
        .filter(|node| matches!(&node.kind, NodeKind::Component { .. }))
        .map(|node| node.id);
    let mut sources: Vec<(NodeId, String)> = Vec::new();
    for id in components.chain(top) {
        let related = painted
            .iter()
            .any(|painted| doc.is_ancestor(*painted, id) || doc.is_ancestor(id, *painted));
        if !related && !sources.iter().any(|(source, _)| *source == id) {
            if let Some(node) = doc.node(id) {
                sources.push((id, node.name.clone()));
            }
        }
        if sources.len() >= MAX_PATTERN_SOURCES {
            break;
        }
    }
    sources
}

// ═══════════════════════════════════════════════════════════════════════════
// Writing
// ═══════════════════════════════════════════════════════════════════════════

/// The command that writes one colour to the selection.
///
/// The engine's own command and the engine's own spellings: `node.set`, with
/// `ids` and `props`, and a colour as the engine's hex — `#RRGGBB`, or
/// `#RRGGBBAA` when the colour is not opaque.
///
/// A paint is a property of whatever is selected, so this takes the whole
/// selection: "make these all this colour" is one operation.
pub fn color_command(
    target: ColorTarget,
    color: EngineColor,
    ids: &[NodeId],
) -> (String, JsonValue) {
    let hex = color.to_css_hex();
    let value = match target {
        // A variable's colour is its own command, not a node property.
        ColorTarget::Variable { id, mode } => {
            return (
                "variable.set".to_owned(),
                serde_json::json!({ "variable": id, "mode": mode, "value": hex }),
            );
        }
        ColorTarget::PageBackground => {
            return (
                "page.setBackground".to_owned(),
                serde_json::json!({ "color": hex }),
            );
        }
        // `fill` and `stroke` take a colour; `textFills` takes a list of
        // paints, and a plain colour is one paint.
        ColorTarget::Fill | ColorTarget::Stroke => JsonValue::String(hex),
        ColorTarget::TextColor => JsonValue::Array(vec![JsonValue::String(hex)]),
    };
    let mut props = serde_json::Map::new();
    props.insert(target.prop_key().to_owned(), value);
    let mut params = serde_json::Map::new();
    params.insert(
        "ids".to_owned(),
        JsonValue::Array(ids.iter().map(|id| JsonValue::from(id.0)).collect()),
    );
    params.insert("props".to_owned(), JsonValue::Object(props));
    ("node.set".to_owned(), JsonValue::Object(params))
}

/// A change the picker asks the engine for.
#[derive(Clone, Debug, PartialEq)]
pub enum ColorAction {
    /// Set one property's colour across the selection.
    Set {
        /// The property being edited.
        target: ColorTarget,
        /// The colour to set.
        color: EngineColor,
        /// The layers it applies to.
        ids: Vec<NodeId>,
    },
    /// Replace one paint of a layer's fill or stroke list.
    SetPaint {
        /// The list being edited.
        slot: PaintSlot,
        /// The layers it applies to.
        ids: Vec<NodeId>,
        /// The paint's index in the list.
        index: usize,
        /// The paint to write.
        paint: Paint,
    },
    /// Save image adjustments as a preset in the file.
    SaveImagePreset {
        /// The preset's name.
        name: String,
        /// The adjustments it holds.
        filters: ImageFilters,
    },
    /// Delete a saved image preset.
    DeleteImagePreset {
        /// The preset's name.
        name: String,
    },
}

impl ColorAction {
    /// The engine command this action is.
    pub fn command(&self) -> (String, JsonValue) {
        match self {
            ColorAction::Set { target, color, ids } => color_command(target.clone(), *color, ids),
            ColorAction::SetPaint {
                slot,
                ids,
                index,
                paint,
            } => {
                let command = match slot {
                    PaintSlot::Fill => "fill.set",
                    PaintSlot::Stroke => "stroke.set",
                };
                let ids: Vec<u64> = ids.iter().map(|id| id.0).collect();
                (
                    command.to_owned(),
                    serde_json::json!({ "ids": ids, "index": index, "paint": paint }),
                )
            }
            ColorAction::SaveImagePreset { name, filters } => (
                "image.savePreset".to_owned(),
                serde_json::json!({ "name": name, "filters": filters }),
            ),
            ColorAction::DeleteImagePreset { name } => (
                "image.deletePreset".to_owned(),
                serde_json::json!({ "name": name }),
            ),
        }
    }
}

/// The surface that runs the picker's changes.
///
/// The Inspector is the one that implements it: the picker asks, and the
/// surface that owns the engine runs the command.
pub trait ColorHost: Sized + 'static {
    /// Run one colour change through the engine.
    fn run_color_action(&mut self, action: ColorAction, cx: &mut Context<Self>);

    /// Open a gesture: the engine holds one undo step open for it.
    ///
    /// A drag on the square is one operation, not one per pointer movement,
    /// so the gesture opens with the first move of the drag and closes when
    /// the pointer is let go.
    fn begin_color_gesture(&mut self, label: &str, cx: &mut Context<Self>) -> bool;

    /// Close a gesture as one undo step.
    fn commit_color_gesture(&mut self, cx: &mut Context<Self>);
}

// ═══════════════════════════════════════════════════════════════════════════
// The picker's own state
// ═══════════════════════════════════════════════════════════════════════════

/// Which control a drag is moving.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorDragKind {
    /// The saturation and brightness square.
    Square,
    /// The hue slider.
    Hue,
    /// The alpha slider.
    Alpha,
}

/// A drag in progress.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorDrag {
    /// Which control is being dragged.
    pub kind: ColorDragKind,
    /// The colour the drag started from.
    ///
    /// The drag is computed from this and the pointer, never accumulated, so
    /// a dropped frame cannot leave the colour disagreeing with the
    /// document.
    pub from: EngineColor,
    /// The colour the drag is on now.
    pub current: EngineColor,
}

/// A gradient stop being dragged.
#[derive(Clone, Debug, PartialEq)]
pub struct GradientDrag {
    /// The stop's index in the gradient.
    pub stop: usize,
    /// The paint list it lives in.
    pub slot: PaintSlot,
    /// The paint's index in that list.
    pub index: usize,
    /// The paint when the drag started: the move is computed from it, never
    /// accumulated, so a dropped frame cannot leave the stop behind.
    pub paint: Paint,
}

/// A field being typed into.
///
/// A buffer, not a second copy of the property: the value becomes real only
/// when Enter hands it to the engine as one semantic operation. The text
/// arrives selected, so the first keystroke replaces it rather than appending
/// to it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorDraft {
    /// Which field is being typed into.
    pub field: ColorField,
    /// The text as typed.
    pub text: String,
    /// Whether the text is selected, so the next keystroke replaces it.
    pub select_all: bool,
}

/// The picker's own state. Presentation only: never in the document.
#[derive(Clone, Debug, Default)]
pub struct ColorPickerState {
    /// Which property's picker is open.
    pub open: Option<ColorTarget>,
    /// The colour model the fields show.
    pub model: ColorModel,
    /// Whether the model menu is open.
    pub menu: bool,
    /// The field being typed into, if one is.
    pub draft: Option<ColorDraft>,
    /// Which menu of the image controls is open, if one is.
    pub image_menu: Option<ImageMenu>,
    /// Whether the blend menu is open.
    pub blend_menu: bool,
    /// The preset name being typed, if one is.
    pub preset: Option<PresetDraft>,
    /// The drag in progress, if one is.
    pub drag: Option<ColorDrag>,
    /// The selected gradient stop.
    pub gradient_stop: usize,
    /// The gradient stop being dragged, if one is.
    pub gradient_drag: Option<GradientDrag>,
    /// The colours the picker has used, most recent first.
    pub recent: Vec<EngineColor>,
    /// The colour the picker is working on.
    ///
    /// Runtime state, refreshed from the model every time the picker is
    /// drawn: the document is the authority, and this is the value a typed
    /// field is turned into a colour from.
    pub working: EngineColor,
    /// The layers a change applies to.
    pub ids: Vec<NodeId>,
}

impl ColorPickerState {
    /// The state a picker starts in.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether the picker is open for a property.
    pub fn is_open(&self, target: &ColorTarget) -> bool {
        self.open.as_ref() == Some(target)
    }

    /// Open the picker for a property, or close it if it is already open.
    ///
    /// Opening a picker for one property closes the other: two pickers open
    /// at once would be two places to change the same document, and only one
    /// of them would be the one the user is looking at.
    pub fn toggle(&mut self, target: ColorTarget) {
        if self.is_open(&target) {
            self.close();
        } else {
            // Whatever was open is given up first, then this one opens: the
            // list of what a picker holds lives in `close` alone.
            self.close();
            self.open = Some(target);
        }
    }

    /// Close the picker and give up whatever it was part-way through.
    pub fn close(&mut self) {
        self.open = None;
        self.menu = false;
        self.draft = None;
        self.image_menu = None;
        self.blend_menu = false;
        self.preset = None;
        self.drag = None;
        self.gradient_stop = 0;
        self.gradient_drag = None;
    }

    /// Whether the picker is part-way through something.
    ///
    /// Read-only, and kept in step with [`Self::cancel`]: the editor's Escape
    /// ladder reads this to decide which rung is on top.
    pub fn is_busy(&self) -> bool {
        self.draft.is_some() || self.preset.is_some()
    }

    /// Give up whatever the picker was part-way through.
    ///
    /// Returns whether anything was given up, so the ladder knows the key was
    /// consumed.
    pub fn cancel(&mut self) -> bool {
        let colour = self.draft.take().is_some();
        let preset = self.preset.take().is_some();
        colour || preset
    }

    /// Handle one keystroke.
    ///
    /// The buffer and the selection are [`TextDraft`]'s grammar; Enter and
    /// Escape keep the picker's own meaning: Enter commits the colour or the
    /// preset name, Escape abandons without touching the document.
    ///
    /// Returns the change the key asks for, if the key was the picker's own.
    pub fn handle_key(&mut self, key: &str) -> Option<ColorAction> {
        // A preset name being typed is the picker's own draft too, and it is
        // handled first: only one draft can be open.
        if self.preset.is_some() {
            let draft = self.preset.as_mut()?;
            let outcome = TextDraft::edit(&mut draft.text, &mut draft.select_all, key);
            return match outcome {
                // Enter: the name is a preset, when it is not empty.
                KeyOutcome::Commit => {
                    let draft = self.preset.take()?;
                    let name = draft.text.trim().to_owned();
                    if name.is_empty() {
                        None
                    } else {
                        Some(ColorAction::SaveImagePreset {
                            name,
                            filters: draft.filters,
                        })
                    }
                }
                // Escape gives the name up and leaves the document alone.
                KeyOutcome::Cancel => {
                    self.preset = None;
                    None
                }
                KeyOutcome::Consumed | KeyOutcome::Ignored => None,
            };
        }
        let draft = self.draft.as_mut()?;
        let outcome = TextDraft::edit(&mut draft.text, &mut draft.select_all, key);
        match outcome {
            // Enter: the text is a colour, when it is one.
            KeyOutcome::Commit => {
                let draft = self.draft.take()?;
                let target = self.open.clone()?;
                let color = field_value(self.model, draft.field, &draft.text, self.working)?;
                // A typed colour is a choice, not a preview: it joins the
                // recent colours.
                self.remember(color);
                Some(ColorAction::Set {
                    target,
                    color,
                    ids: self.ids.clone(),
                })
            }
            // Escape gives the field up and leaves the document alone.
            KeyOutcome::Cancel => {
                self.draft = None;
                None
            }
            // The keys the buffer took, and the ones it did not: either way
            // there is nothing for the picker to ask the engine for.
            KeyOutcome::Consumed | KeyOutcome::Ignored => None,
        }
    }

    /// Remember a colour, the way figcraft does.
    ///
    /// By eight-bit value: a document stores colours rounded to eight bits,
    /// so the colour picked and the one read back differ by a fraction and
    /// would show as two identical swatches.
    pub fn remember(&mut self, color: EngineColor) {
        self.recent.retain(|x| x.to_rgba8() != color.to_rgba8());
        self.recent.insert(0, color);
        self.recent.truncate(16);
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The fields
// ═══════════════════════════════════════════════════════════════════════════

/// What a field shows for a colour.
fn field_text(model: ColorModel, field: ColorField, color: EngineColor) -> String {
    match field {
        // figcraft's hex field shows the engine's `to_hex`: `RRGGBB`, with no
        // `#`. The field accepts a hex with or without one, and a colour
        // name.
        ColorField::Hex => color.to_hex(),
        ColorField::Red => color.to_rgba8()[0].to_string(),
        ColorField::Green => color.to_rgba8()[1].to_string(),
        ColorField::Blue => color.to_rgba8()[2].to_string(),
        ColorField::Hue => {
            let hsb = Hsb::from_color(color);
            format!("{}", hsb.h.round() as i64)
        }
        ColorField::Saturation => {
            let value = match model {
                ColorModel::Hsl => Hsl::from_color(color).s,
                _ => Hsb::from_color(color).s,
            };
            format!("{}", (value * 100.0).round() as i64)
        }
        ColorField::Lightness => {
            format!("{}", (Hsl::from_color(color).l * 100.0).round() as i64)
        }
        ColorField::Brightness => {
            format!("{}", (Hsb::from_color(color).b * 100.0).round() as i64)
        }
        // The engine's own CSS spelling: hex when opaque, `rgba(…)` when not.
        ColorField::Css => color.to_css(),
        ColorField::Alpha => format!("{}", (color.a * 100.0).round() as i64),
    }
}

/// The colour a typed field means.
///
/// `None` when the text is not a value this field can hold, so a field that
/// cannot be read commits nothing rather than committing a default.
fn field_value(
    model: ColorModel,
    field: ColorField,
    text: &str,
    current: EngineColor,
) -> Option<EngineColor> {
    match field {
        // A hex field takes a hex or a colour name, and keeps the current
        // alpha unless the hex carries one of its own.
        ColorField::Hex => EngineColor::from_hex_or_name(text)
            .map(|hex| hex.with_alpha(if hex.a < 1.0 { hex.a } else { current.a })),
        ColorField::Red | ColorField::Green | ColorField::Blue => {
            let typed = number(text)?;
            let [r, g, b, _] = current.to_rgba8();
            let mut rgb = [r, g, b];
            let index = match field {
                ColorField::Red => 0,
                ColorField::Green => 1,
                _ => 2,
            };
            rgb[index] = typed.clamp(0.0, 255.0).round() as u8;
            Some(EngineColor::new(
                f32::from(rgb[0]) / 255.0,
                f32::from(rgb[1]) / 255.0,
                f32::from(rgb[2]) / 255.0,
                current.a,
            ))
        }
        ColorField::Hue
        | ColorField::Saturation
        | ColorField::Lightness
        | ColorField::Brightness => {
            let typed = number(text)?;
            let hsl = model == ColorModel::Hsl;
            let (h, s, l) = if hsl {
                let value = Hsl::from_color(current);
                (value.h, value.s, value.l)
            } else {
                let value = Hsb::from_color(current);
                (value.h, value.s, value.b)
            };
            let mut parts = [h, s * 100.0, l * 100.0];
            let index = match field {
                ColorField::Hue => 0,
                ColorField::Saturation => 1,
                _ => 2,
            };
            parts[index] = if index == 0 {
                typed.rem_euclid(360.0) as f32
            } else {
                typed.clamp(0.0, 100.0) as f32
            };
            let (h, s, l) = (parts[0], parts[1] / 100.0, parts[2] / 100.0);
            let color = if hsl {
                Hsl { h, s, l }.to_color()
            } else {
                Hsb { h, s, b: l }.to_color()
            };
            Some(color.with_alpha(current.a))
        }
        // The CSS field carries the alpha in its own text.
        ColorField::Css => EngineColor::parse_css(text),
        ColorField::Alpha => {
            let typed = number(text)?;
            Some(current.with_alpha((typed / 100.0).clamp(0.0, 1.0) as f32))
        }
    }
}

/// A number a field can hold.
///
/// `None` when the text is not a number, so a field that cannot be read
/// commits nothing rather than committing a default.
fn number(text: &str) -> Option<f64> {
    let value: f64 = text.trim().parse().ok()?;
    value.is_finite().then_some(value)
}

// ═══════════════════════════════════════════════════════════════════════════
// The panel
// ═══════════════════════════════════════════════════════════════════════════

/// The size of the saturation and brightness square.
const SQUARE: f32 = 208.0;

/// The height of the hue slider.
const HUE_HEIGHT: f32 = 18.0;

/// The height of the alpha slider.
const ALPHA_HEIGHT: f32 = 16.0;

/// The width of the hue and alpha sliders.
const SLIDER: f32 = SQUARE;

/// The number of segments in the hue strip.
///
/// figcraft's `hue_slider` builds twelve: one for every thirty degrees of hue.
pub const HUE_SEGMENTS: usize = 12;

/// The diameter of a slider's knob.
const KNOB: f32 = 12.0;

/// Where the draggable controls are on screen.
///
/// Recorded while they are painted, because a pointer position is a position
/// on the screen and the panel needs to know where its own controls are. The
/// recording is per render: the element that writes it and the element that
/// reads it are the same render's tree.
#[derive(Clone, Default)]
struct DragAreas {
    square: Rc<RefCell<Option<Bounds<Pixels>>>>,
    hue: Rc<RefCell<Option<Bounds<Pixels>>>>,
    alpha: Rc<RefCell<Option<Bounds<Pixels>>>>,
    gradient: Rc<RefCell<Option<Bounds<Pixels>>>>,
}

/// The colour picker, as an element.
///
/// Everything it needs is passed in: the model to show, the panel's own
/// state, and the surface that runs the changes. It returns an element, so
/// the Inspector can put it under a row of its own and a test can put it in a
/// window on its own.
pub fn panel<T: ColorHost>(
    model: &ColorPickerModel,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    // The state holds what a keystroke needs: the colour the fields are
    // showing and the layers a change applies to. The document is the
    // authority, and the model is read out of it every time the picker is
    // drawn.
    {
        let mut state = state.borrow_mut();
        state.working = model.working;
        state.ids = model.ids.clone();
    }
    let areas = DragAreas::default();
    let moving = state.clone();
    let releasing = state.clone();
    let moving_areas = areas.clone();
    let target = model.target.clone();
    let ids = model.ids.clone();
    let mut column = div()
        .flex()
        .flex_col()
        .gap_2()
        .id("color-picker")
        .debug_selector(|| "color-picker".to_owned())
        .on_mouse_move(
            cx.listener(move |host, event: &gpui::MouseMoveEvent, _window, cx| {
                drag_moved(
                    host,
                    target.clone(),
                    &ids,
                    &moving_areas,
                    &moving,
                    event.position,
                    cx,
                );
            }),
        )
        .on_mouse_up(
            MouseButton::Left,
            cx.listener(move |host, _event, _window, cx| {
                // The borrow ends with the statement, so the second one below
                // is not a borrow of a borrow.
                let drag = releasing.borrow_mut().drag.take();
                let stop = releasing.borrow_mut().gradient_drag.take();
                if let Some(drag) = drag {
                    // A drag records only the colour it ended on: the moves
                    // along the way are previews, not choices.
                    releasing.borrow_mut().remember(drag.current);
                    host.commit_color_gesture(cx);
                } else if stop.is_some() {
                    // A stop's drag is one undo step, like the square's.
                    host.commit_color_gesture(cx);
                }
            }),
        );
    column = column.child(header(model, state.clone(), cx));
    // The paint's kind and blend come before whatever edits it, as the
    // reference orders them.
    column = column.child(paint_rows(model, state.clone(), cx));
    // An image paint has no colour to pick: its own controls take the place
    // of the square, the sliders and the colour fields. A gradient's stops are
    // its own bar, for the same reason.
    if model.image.is_some() {
        column = column.child(image_controls(model, state.clone(), cx));
    } else if let Some(PaintKind::Gradient(gradient)) =
        model.paint.as_ref().map(|target| &target.paint.kind)
    {
        column = column.child(gradient_controls(
            model,
            gradient,
            &areas,
            state.clone(),
            cx,
        ));
    } else if let Some(PaintKind::Pattern(pattern)) =
        model.paint.as_ref().map(|target| &target.paint.kind)
    {
        column = column.child(pattern_controls(model, pattern, state.clone(), cx));
    } else {
        column = column.child(square(model, &areas, state.clone(), cx));
        column = column.child(hue_slider(model, &areas, state.clone(), cx));
        column = column.child(alpha_slider(model, &areas, state.clone(), cx));
        column = column.child(model_row(model, state.clone(), cx));
        if model.outside_srgb {
            column = column.child(note("Outside sRGB"));
        }
        if model.alpha_is_not_opaque() {
            column = column.child(note(ALPHA_NOT_SAVED));
        }
    }
    if !model.page_colors.is_empty() {
        column = column.child(swatch_row(
            "On this page",
            &model.page_colors,
            model,
            state.clone(),
            cx,
        ));
    }
    if !model.recent.is_empty() {
        column = column.child(swatch_row("Recent", &model.recent, model, state, cx));
    }
    column.into_any_element()
}

/// The picker for one property of the current selection, if it is open.
///
/// The convenience the Inspector uses: it reads the engine's document, builds
/// the model and draws the picker, or draws nothing when the picker is
/// closed.
pub fn picker<T: ColorHost>(
    doc: &Document,
    selection: &[NodeId],
    page: Option<NodeId>,
    target: ColorTarget,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> Option<AnyElement> {
    if !state.borrow().is_open(&target) {
        return None;
    }
    let recent = state.borrow().recent.clone();
    let model = ColorPickerModel::read(doc, selection, target, page, &recent);
    Some(panel(&model, state, cx))
}

/// The header: what is being edited, and the button that closes it.
fn header<T: ColorHost>(
    model: &ColorPickerModel,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let word = match model.paint.as_ref().map(|target| &target.paint.kind) {
        Some(PaintKind::Image(_)) => "Image",
        Some(PaintKind::Gradient(_)) => "Gradient",
        Some(PaintKind::Pattern(_)) => "Pattern",
        // A solid paint's colour says its own name; a disagreement or an
        // absence has its word.
        Some(PaintKind::Solid { .. }) | None => match model.color {
            Fold::One(_) => "",
            Fold::Mixed => MIXED,
            Fold::Unset => NOT_SET,
        },
    };
    let closing = state.clone();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .text_xs()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child(model.target.label())
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_tertiary))
                        .child(word.to_owned()),
                ),
        )
        .child(
            div()
                .id("color-picker-close")
                .debug_selector(|| "color-picker-close".to_owned())
                .px(px(6.0))
                .py(px(3.0))
                .rounded_sm()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child("✕")
                .on_click(cx.listener(move |host, _event, _window, cx| {
                    let was_dragging = closing.borrow().drag.is_some();
                    closing.borrow_mut().close();
                    if was_dragging {
                        host.commit_color_gesture(cx);
                    }
                    cx.notify();
                })),
        )
}

/// The saturation and brightness square.
///
/// White to the hue across, transparent to black down: the hue is the
/// horizontal axis, the brightness the vertical one, and the saturation the
/// distance from the left.
fn square<T: ColorHost>(
    model: &ColorPickerModel,
    areas: &DragAreas,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let hsb = Hsb::from_color(model.working);
    let hue = hue_color(hsb.h);
    let writer = areas.square.clone();
    let dragging = state.clone();
    let areas = areas.clone();
    let knob = knob_at(
        hsb.s * SQUARE,
        (1.0 - hsb.b) * SQUARE,
        gpui_color(model.working),
    );
    let inner = div()
        .absolute()
        .inset_0()
        .child(div().absolute().inset_0().bg(linear_gradient(
            90.,
            linear_color_stop(gpui::white(), 0.0),
            linear_color_stop(hue, 1.0),
        )))
        .child(div().absolute().inset_0().bg(linear_gradient(
            180.,
            linear_color_stop(gpui::transparent_black(), 0.0),
            linear_color_stop(gpui::black(), 1.0),
        )));
    let target = model.target.clone();
    let ids = model.ids.clone();
    let alpha = model.working.a;
    let hue_at_down = hsb.h;
    div()
        .on_children_prepainted(move |bounds, _window, _cx| {
            if let Some(bounds) = bounds.first() {
                *writer.borrow_mut() = Some(*bounds);
            }
        })
        .id("color-picker-square")
        .debug_selector(|| "color-picker-square".to_owned())
        .relative()
        .w(px(SQUARE))
        .h(px(SQUARE))
        .rounded_sm()
        .overflow_hidden()
        .child(inner)
        .child(knob)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |host, event: &gpui::MouseDownEvent, _window, cx| {
                let Some(bounds) = bounds_of(&areas.square) else {
                    return;
                };
                let color = square_at(bounds, event.position, hue_at_down, alpha);
                host.begin_color_gesture("Color", cx);
                dragging.borrow_mut().drag = Some(ColorDrag {
                    kind: ColorDragKind::Square,
                    from: color,
                    current: color,
                });
                apply(
                    host,
                    target.clone(),
                    color,
                    &ids,
                    &dragging,
                    Live::Dragging,
                    cx,
                );
            }),
        )
}

// THE SEGMENTS THE HUE STRIP WAS PAINTED WITH.
//
// The paint records what it puts down, so a test can read the strip the way
// the screen shows it rather than the way the code means it. A thread-local,
// because the paint happens on the thread that draws the window.
#[cfg(test)]
thread_local! {
    static HUE_PAINTED: RefCell<Vec<HueSegment>> = const { RefCell::new(Vec::new()) };
}

/// The segments the last hue strip painted, and an empty list again.
#[cfg(test)]
fn take_painted_hue() -> Vec<HueSegment> {
    HUE_PAINTED.with(|painted| std::mem::take(&mut *painted.borrow_mut()))
}

/// The hue slider.
///
/// The strip is a rainbow: figcraft's `hue_slider` walks the hue from 0 to 360
/// in twelve steps and puts a vertex at each, so the colour at a point is the
/// hue at that point. The port drew a gradient between the two ends of the hue
/// instead, and the two ends are the same colour -- so the strip was a flat
/// red bar, and the only way to pick a hue was to drag a knob along it.
fn hue_slider<T: ColorHost>(
    model: &ColorPickerModel,
    areas: &DragAreas,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let hsb = Hsb::from_color(model.working);
    let writer = areas.hue.clone();
    let dragging = state.clone();
    let areas = areas.clone();
    let strip = canvas(
        |_bounds, _window, _cx| {},
        move |bounds, _prepaint, window, _cx| {
            // The last frame is the strip as it is on the screen: a window
            // draws more than once, and the test wants what is showing.
            #[cfg(test)]
            HUE_PAINTED.with(|painted| painted.borrow_mut().clear());
            for segment in hue_segments(bounds) {
                window.paint_quad(PaintQuad {
                    bounds: segment.bounds,
                    corner_radii: Corners::all(px(0.0)),
                    background: linear_gradient(
                        90.,
                        linear_color_stop(segment.from, 0.0),
                        linear_color_stop(segment.to, 1.0),
                    ),
                    border_widths: Default::default(),
                    border_color: gpui::transparent_black(),
                    border_style: Default::default(),
                });
                #[cfg(test)]
                HUE_PAINTED.with(|painted| painted.borrow_mut().push(segment));
            }
        },
    )
    .absolute()
    .inset_0();
    let knob = knob_at((hsb.h / 360.0) * SLIDER, 0.0, gpui_color(model.working));
    let target = model.target.clone();
    let ids = model.ids.clone();
    let working = model.working;
    div()
        .on_children_prepainted(move |bounds, _window, _cx| {
            if let Some(bounds) = bounds.first() {
                *writer.borrow_mut() = Some(*bounds);
            }
        })
        .id("color-picker-hue")
        .debug_selector(|| "color-picker-hue".to_owned())
        .relative()
        .w(px(SLIDER))
        .h(px(HUE_HEIGHT))
        .rounded_sm()
        .overflow_hidden()
        .child(strip)
        .child(knob)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |host, event: &gpui::MouseDownEvent, _window, cx| {
                let Some(bounds) = bounds_of(&areas.hue) else {
                    return;
                };
                let color = hue_at(bounds, event.position, working);
                host.begin_color_gesture("Color", cx);
                dragging.borrow_mut().drag = Some(ColorDrag {
                    kind: ColorDragKind::Hue,
                    from: color,
                    current: color,
                });
                apply(
                    host,
                    target.clone(),
                    color,
                    &ids,
                    &dragging,
                    Live::Dragging,
                    cx,
                );
            }),
        )
}

/// The alpha slider: the colour, from transparent to opaque, over a
/// checkerboard.
fn alpha_slider<T: ColorHost>(
    model: &ColorPickerModel,
    areas: &DragAreas,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let alpha = model.working.a;
    let writer = areas.alpha.clone();
    let dragging = state.clone();
    let areas = areas.clone();
    let working = model.working;
    let gradient = div().absolute().inset_0().bg(linear_gradient(
        90.,
        linear_color_stop(gpui_color(model.working).alpha(0.0), 0.0),
        linear_color_stop(gpui_color(model.working).alpha(1.0), 1.0),
    ));
    let knob = knob_at(alpha * SLIDER, 0.0, gpui_color(model.working));
    let target = model.target.clone();
    let ids = model.ids.clone();
    div()
        .on_children_prepainted(move |bounds, _window, _cx| {
            if let Some(bounds) = bounds.first() {
                *writer.borrow_mut() = Some(*bounds);
            }
        })
        .id("color-picker-alpha")
        .debug_selector(|| "color-picker-alpha".to_owned())
        .relative()
        .w(px(SLIDER))
        .h(px(ALPHA_HEIGHT))
        .rounded_sm()
        .overflow_hidden()
        .bg(checkerboard(gpui_color(model.working), 8.0))
        .child(gradient)
        .child(knob)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |host, event: &gpui::MouseDownEvent, _window, cx| {
                let Some(bounds) = bounds_of(&areas.alpha) else {
                    return;
                };
                let color = alpha_at(bounds, event.position, working);
                host.begin_color_gesture("Color", cx);
                dragging.borrow_mut().drag = Some(ColorDrag {
                    kind: ColorDragKind::Alpha,
                    from: color,
                    current: color,
                });
                apply(
                    host,
                    target.clone(),
                    color,
                    &ids,
                    &dragging,
                    Live::Dragging,
                    cx,
                );
            }),
        )
}

/// The colour model row: the model menu, the model's fields, and the alpha.
fn model_row<T: ColorHost>(
    model: &ColorPickerModel,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let current = state.borrow().model;
    let mut row = div().flex().items_center().gap_1();
    row = row.child(model_menu(current, state.clone(), cx));
    for field in current.fields() {
        row = row.child(field_box(model, current, field, state.clone(), cx));
    }
    if current.has_alpha_field() {
        row = row.child(field_box(
            model,
            current,
            ColorField::Alpha,
            state.clone(),
            cx,
        ));
    }
    row
}

/// The model menu: the trigger, and the list under it while it is open.
fn model_menu<T: ColorHost>(
    current: ColorModel,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let open = state.borrow().menu;
    let toggling = state.clone();
    let trigger = div()
        .id("color-picker-model")
        .debug_selector(|| "color-picker-model".to_owned())
        .min_w(px(46.0))
        .px(px(6.0))
        .py(px(5.0))
        .rounded_sm()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(current.label())
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            let mut state = toggling.borrow_mut();
            state.menu = !state.menu;
            drop(state);
            cx.notify();
        }));
    if !open {
        return trigger.into_any_element();
    }
    let choosing = state.clone();
    let mut menu = div()
        .flex()
        .flex_col()
        .gap_1()
        .p(px(5.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border));
    for model in ColorModel::ALL {
        let chosen = model == current;
        let choosing = choosing.clone();
        menu = menu.child(
            div()
                .id(SharedString::from(format!(
                    "color-picker-model-{}",
                    model.label()
                )))
                .debug_selector({
                    let label = model.label();
                    move || format!("color-picker-model-{label}")
                })
                .px(px(6.0))
                .py(px(4.0))
                .rounded_sm()
                .text_xs()
                .text_color(rgb(if chosen {
                    theme::tokens_now().accent
                } else {
                    theme::tokens_now().text_secondary
                }))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child(model.label())
                .on_click(cx.listener(move |_host, _event, _window, cx| {
                    let mut state = choosing.borrow_mut();
                    state.model = model;
                    state.menu = false;
                    state.draft = None;
                    drop(state);
                    cx.notify();
                })),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(trigger)
        .child(menu)
        .into_any_element()
}

/// One field of the colour model row.
fn field_box<T: ColorHost>(
    model: &ColorPickerModel,
    current: ColorModel,
    field: ColorField,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let text = field_text(current, field, model.working);
    let shown_text = text.clone();
    let draft = state
        .borrow()
        .draft
        .as_ref()
        .filter(|draft| draft.field == field)
        .map(|draft| draft.text.clone());
    let shown = draft.unwrap_or_else(|| {
        let suffix = field.suffix();
        if suffix.is_empty() {
            shown_text
        } else {
            format!("{shown_text}{suffix}")
        }
    });
    let selector = format!("color-picker-field-{}", field.slug());
    let drafting = state.clone();
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector.clone())
        .min_w(px(32.0))
        .px(px(6.0))
        .py(px(5.0))
        .rounded_sm()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_text()
        .child(shown)
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            let mut state = drafting.borrow_mut();
            state.draft = Some(ColorDraft {
                field,
                text: text.clone(),
                select_all: true,
            });
            drop(state);
            cx.notify();
        }))
}

/// A row of swatches: the document's colours, or the recent ones.
fn swatch_row<T: ColorHost>(
    label: &'static str,
    colors: &[EngineColor],
    model: &ColorPickerModel,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let mut row = div().flex().flex_wrap().items_center().gap_1();
    for (index, color) in colors.iter().enumerate() {
        let picking = state.clone();
        let selector = format!(
            "{}-swatch-{}",
            label.to_lowercase().replace(' ', "-"),
            index
        );
        let target = model.target.clone();
        let ids = model.ids.clone();
        let color = *color;
        row = row.child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .size(px(14.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(theme::tokens_now().border))
                .bg(rgba(rgba_u32(color)))
                .cursor_pointer()
                .hover(|style| style.opacity(0.8))
                .on_click(cx.listener(move |host, _event, _window, cx| {
                    apply(
                        host,
                        target.clone(),
                        color,
                        &ids,
                        &picking,
                        Live::Finished,
                        cx,
                    );
                })),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(label.to_owned()),
        )
        .child(row)
}

/// A note under the fields.
fn note(text: &'static str) -> impl IntoElement {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text.to_owned())
}

// ═══════════════════════════════════════════════════════════════════════════
// The controls
// ═══════════════════════════════════════════════════════════════════════════

/// The knob on a slider or the square.
///
/// A ring, so it reads on any colour underneath it.
fn knob_at(x: f32, y: f32, color: Hsla) -> impl IntoElement {
    div()
        .absolute()
        .left(px(x - KNOB / 2.0))
        .top(px(y - KNOB / 2.0))
        .size(px(KNOB))
        .rounded_full()
        .border_1()
        .border_color(rgb(0x000000))
        .bg(rgba(rgba_u32(EngineColor::from_rgba8(255, 255, 255, 0))))
        .child(
            div()
                .size_full()
                .rounded_full()
                .border_2()
                .border_color(rgb(0xffffff))
                .opacity(0.0)
                .bg(color),
        )
}

/// The colour at a hue, at full saturation and brightness.
///
/// The engine's own conversion, unchanged: `figcraft_doc::color::Hsb` is the
/// model the picker's fields show and the one its squares are drawn from, so
/// the strip and the square cannot disagree about a hue.
fn hue_color(hue: f32) -> Hsla {
    gpui_color(
        Hsb {
            h: hue,
            s: 1.0,
            b: 1.0,
        }
        .to_color(),
    )
}

/// The colours the hue strip is drawn from, one per boundary.
///
/// figcraft's `hue_slider` walks the hue from 0 to 360 in `n` steps and puts a
/// vertex at each, so the strip is a rainbow. A gradient between the two ends
/// of the hue would be a gradient between red and red, because the hue comes
/// back round to where it started: the strip was a flat red bar.
pub fn hue_strip() -> [Hsla; HUE_SEGMENTS + 1] {
    let mut strip = [gpui::white(); HUE_SEGMENTS + 1];
    for (index, slot) in strip.iter_mut().enumerate() {
        let hue = (index as f32 / HUE_SEGMENTS as f32) * 360.0;
        *slot = hue_color(hue);
    }
    strip
}

/// One segment of the hue strip: the box it covers and the colours at its two
/// ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HueSegment {
    /// The box the segment covers.
    pub bounds: Bounds<Pixels>,
    /// The colour at the segment's left edge.
    pub from: Hsla,
    /// The colour at the segment's right edge.
    pub to: Hsla,
}

/// The segments the hue strip is painted with.
///
/// The same shape as figcraft's mesh: a vertex every thirty degrees of hue,
/// and a band between each pair. The bands are what the strip is drawn from,
/// so a test can ask the strip what colour it is at a point.
pub fn hue_segments(bounds: Bounds<Pixels>) -> Vec<HueSegment> {
    let strip = hue_strip();
    let width = f32::from(bounds.size.width) / HUE_SEGMENTS as f32;
    (0..HUE_SEGMENTS)
        .map(|index| HueSegment {
            bounds: Bounds {
                origin: point(bounds.origin.x + px(width * index as f32), bounds.origin.y),
                // A half point of overlap, so two neighbouring bands cannot
                // leave a hairline between them.
                size: size(px(width + 0.5), bounds.size.height),
            },
            from: strip[index],
            to: strip[index + 1],
        })
        .collect()
}

/// The engine's colour, as the panel draws it.
fn gpui_color(color: EngineColor) -> Hsla {
    rgba(rgba_u32(color)).into()
}

/// The engine's colour as the eight-bit value GPUI's `rgba` takes.
fn rgba_u32(color: EngineColor) -> u32 {
    let [r, g, b, a] = color.to_rgba8();
    u32::from_be_bytes([r, g, b, a])
}

/// Where a control was painted, if it has been.
fn bounds_of(cell: &Rc<RefCell<Option<Bounds<Pixels>>>>) -> Option<Bounds<Pixels>> {
    cell.borrow().as_ref().copied()
}

/// The colour at a point in the square.
fn square_at(bounds: Bounds<Pixels>, at: Point<Pixels>, hue: f32, alpha: f32) -> EngineColor {
    let s = ((at.x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0);
    let b = 1.0 - ((at.y - bounds.origin.y) / bounds.size.height).clamp(0.0, 1.0);
    Hsb { h: hue, s, b }.to_color().with_alpha(alpha)
}

/// The colour at a point on the hue slider.
///
/// The hue moves; the saturation and the brightness stay where they were,
/// because the slider is about the hue.
fn hue_at(bounds: Bounds<Pixels>, at: Point<Pixels>, color: EngineColor) -> EngineColor {
    let t = ((at.x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0);
    let hsb = Hsb::from_color(color);
    Hsb {
        h: (t * 360.0).clamp(0.0, 359.9),
        s: hsb.s,
        b: hsb.b,
    }
    .to_color()
    .with_alpha(color.a)
}

/// The colour at a point on the alpha slider.
fn alpha_at(bounds: Bounds<Pixels>, at: Point<Pixels>, color: EngineColor) -> EngineColor {
    let t = ((at.x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0);
    color.with_alpha(t)
}

/// Move a drag on, and write the colour it lands on.
fn drag_moved<T: ColorHost>(
    host: &mut T,
    target: ColorTarget,
    ids: &[NodeId],
    areas: &DragAreas,
    state: &Rc<RefCell<ColorPickerState>>,
    at: Point<Pixels>,
    cx: &mut Context<T>,
) {
    // A gradient stop is dragged along its bar, and the paint it lives in is
    // written as it moves.
    let stop_drag = state.borrow().gradient_drag.clone();
    if let Some(drag) = stop_drag {
        let Some(bounds) = bounds_of(&areas.gradient) else {
            return;
        };
        let position = ((at.x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0);
        let mut paint = drag.paint.clone();
        if let PaintKind::Gradient(gradient) = &mut paint.kind {
            if let Some(stop) = gradient.stops.get_mut(drag.stop) {
                stop.position = position;
            }
        }
        write_paint_at(host, drag.slot, drag.index, paint, ids, cx);
        return;
    }
    let Some(drag) = state.borrow().drag else {
        return;
    };
    let color = match drag.kind {
        ColorDragKind::Square => {
            let Some(bounds) = bounds_of(&areas.square) else {
                return;
            };
            let hsb = Hsb::from_color(drag.from);
            square_at(bounds, at, hsb.h, drag.from.a)
        }
        ColorDragKind::Hue => {
            let Some(bounds) = bounds_of(&areas.hue) else {
                return;
            };
            hue_at(bounds, at, drag.from)
        }
        ColorDragKind::Alpha => {
            let Some(bounds) = bounds_of(&areas.alpha) else {
                return;
            };
            alpha_at(bounds, at, drag.from)
        }
    };
    state.borrow_mut().drag = Some(ColorDrag {
        kind: drag.kind,
        from: drag.from,
        current: color,
    });
    apply(host, target, color, ids, state, Live::Dragging, cx);
}

/// Whether a colour being written is still moving under the pointer or is the
/// final one. Named so a call site cannot read as a bare `true`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Live {
    /// The pointer is still moving: the colour is a preview.
    Dragging,
    /// The colour is final: it joins the recent colours.
    Finished,
}

/// Remember a colour, unless the change was a preview.
///
/// A drag's moves are previews, not choices: only the colour the drag ended
/// on joins the recent colours, which is why a drag does not fill the list
/// with every colour it passed through.
fn remember_if_finished(state: &Rc<RefCell<ColorPickerState>>, color: EngineColor, live: Live) {
    if live == Live::Finished {
        state.borrow_mut().remember(color);
    }
}

/// Write one colour, and remember it.
fn apply<T: ColorHost>(
    host: &mut T,
    target: ColorTarget,
    color: EngineColor,
    ids: &[NodeId],
    state: &Rc<RefCell<ColorPickerState>>,
    live: Live,
    cx: &mut Context<T>,
) {
    remember_if_finished(state, color, live);
    host.run_color_action(
        ColorAction::Set {
            target,
            color,
            ids: ids.to_vec(),
        },
        cx,
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// The paint's rows
// ═══════════════════════════════════════════════════════════════════════════

/// The paint's kind row and blend row, in the reference's order.
///
/// Drawn for whatever paint the picker edits; a picker with no paint (a
/// variable's colour) draws neither.
fn paint_rows<T: ColorHost>(
    model: &ColorPickerModel,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some(target) = model.paint.clone() else {
        return div().into_any_element();
    };
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(kind_row(model, &target, cx))
        .child(blend_row(model, &target, state, cx))
        .into_any_element()
}

/// The paint's kind: one tab per kind the reference offers.
///
/// A tab switches the paint's kind and keeps what it can: a gradient keeps the
/// stops of the gradient it replaces, and every kind keeps the paint's
/// opacity, its visibility and its blend mode. The image and pattern tabs need
/// something this picker has no row for (a file, a layer to tile), so they are
/// drawn disabled with the reason.
fn kind_row<T: ColorHost>(
    model: &ColorPickerModel,
    target: &PaintTarget,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let current = PaintKindChoice::of(&target.paint);
    let mut row = div().flex().flex_wrap().items_center().gap_1();
    for choice in PaintKindChoice::ALL {
        let active = choice == current;
        let next = match choice {
            // A pattern needs a layer to tile: the first source the document
            // offers is the one the tab takes.
            PaintKindChoice::Pattern => model
                .pattern
                .as_ref()
                .and_then(|pattern| pattern.sources.first())
                .map(|(id, _)| PaintKind::Pattern(PatternPaint::new(id.0))),
            _ => choice.switched(&target.paint),
        };
        let enabled = active || next.is_some();
        let selector = format!("color-picker-kind-{}", choice.slug());
        let target = target.clone();
        let ids = model.ids.clone();
        let mut tab = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector.clone())
            .flex()
            .items_center()
            .gap_1()
            .px(px(6.0))
            .py(px(4.0))
            .rounded_sm()
            .text_xs()
            .bg(rgb(if active {
                theme::tokens_now().hover
            } else {
                theme::tokens_now().bg
            }))
            .border_1()
            .border_color(rgb(if active {
                theme::tokens_now().accent
            } else {
                theme::BORDER_SOFT
            }))
            .text_color(rgb(if enabled {
                theme::tokens_now().text_secondary
            } else {
                theme::tokens_now().text_tertiary
            }))
            .when(enabled, |style| {
                style
                    .cursor_pointer()
                    .hover(|hover| hover.bg(rgb(theme::tokens_now().hover)))
            })
            .child(choice.label());
        if let Some(reason) = choice.unavailable().filter(|_| !enabled) {
            tab = tab.child(
                div()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(format!("· {reason}")),
            );
        }
        row = row.child(tab.on_click(cx.listener(move |host, _event, _window, cx| {
            if active {
                return;
            }
            let Some(kind) = choice.switched(&target.paint) else {
                return;
            };
            let mut paint = target.paint.clone();
            paint.kind = kind;
            write_paint(host, &target, paint, &ids, cx);
        })));
    }
    row
}

/// The paint's blend mode, with the reference's menu.
///
/// The menu's rows and groups are the ones [`blend_menu`] builds for the
/// Inspector's own blend menus: pass-through is left out, because a paint is
/// not a layer.
fn blend_row<T: ColorHost>(
    model: &ColorPickerModel,
    target: &PaintTarget,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let open = state.borrow().blend_menu;
    let toggling = state.clone();
    let trigger = div()
        .id("color-picker-blend")
        .debug_selector(|| "color-picker-blend".to_owned())
        .min_w(px(96.0))
        .px(px(6.0))
        .py(px(5.0))
        .rounded_sm()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(target.paint.blend.label())
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            let mut state = toggling.borrow_mut();
            state.blend_menu = !state.blend_menu;
            drop(state);
            cx.notify();
        }));
    let mut column = div().flex().flex_col().gap_1().child(trigger);
    if open {
        let menu = blend_menu(
            &MenuSelection {
                count: 1,
                pass_through: false,
            },
            |blend| MenuCommand::bare(blend.label()),
        );
        let mut rows = div()
            .flex()
            .flex_col()
            .gap_1()
            .p(px(5.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::tokens_now().border));
        for entry in menu.entries() {
            match entry {
                MenuEntry::Item(item) => {
                    // The blend menu's rows carry the mode they preview.
                    let Some(blend) = item.preview else {
                        continue;
                    };
                    let choosing = state.clone();
                    let target = target.clone();
                    let ids = model.ids.clone();
                    let chosen = target.paint.blend == blend;
                    rows = rows.child(image_menu_item::<T>(
                        format!("color-picker-blend-{}", blend_slug(blend)),
                        item.label.to_string(),
                        chosen,
                        move |host, cx| {
                            choosing.borrow_mut().blend_menu = false;
                            let mut paint = target.paint.clone();
                            paint.blend = blend;
                            write_paint(host, &target, paint, &ids, cx);
                            cx.notify();
                        },
                        cx,
                    ));
                }
                MenuEntry::Separator => {
                    rows = rows.child(div().h(px(1.0)).bg(rgb(theme::BORDER_SOFT)));
                }
                // The blend menu has no submenus.
                MenuEntry::Submenu { .. } => {}
            }
        }
        column = column.child(rows);
    }
    column.into_any_element()
}

/// A short stable name for a blend mode, used for element ids.
fn blend_slug(blend: BlendMode) -> String {
    blend.label().to_lowercase().replace(' ', "-")
}

// ═══════════════════════════════════════════════════════════════════════════
// The image paint's controls
// ═══════════════════════════════════════════════════════════════════════════

/// The image paint's controls, in the reference's order.
///
/// # The video fill's row
///
/// figcraft draws `video_fill::controls` first: a video image has play, scrub
/// and time controls above its other settings. Spool has that row ported
/// (`widget_video_fill::video_fill_controls`), but it takes a
/// `VideoPreviewHandle`, the video's `Timing` and the base document, and this
/// picker holds none of them: its model is a paint, not a media session. So
/// the row is not mounted here; the surface that holds those three draws it
/// above this column. This is the seam, and it is the only part of the
/// reference's image controls that is not here.
fn image_controls<T: ColorHost>(
    model: &ColorPickerModel,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some(target) = model.paint.clone() else {
        return div().into_any_element();
    };
    let Some(image) = target.image().cloned() else {
        return div().into_any_element();
    };
    let Some(settings) = model.image.clone() else {
        return div().into_any_element();
    };
    let mut column = div()
        .flex()
        .flex_col()
        .gap_2()
        .child(scale_row(model, &target, &image, state.clone(), cx))
        .child(profile_row(&settings))
        .child(presets_row(
            model,
            &target,
            &image,
            &settings,
            state.clone(),
            cx,
        ));
    for filter in ImageFilter::ALL {
        column = column.child(filter_row(model, &target, &image, filter, cx));
    }
    column.into_any_element()
}

/// Write an image paint back through the picker's write path.
///
/// The whole paint goes back, not just the image: the engine replaces the
/// paint at its index, so everything around it has to come along.
fn write_image<T: ColorHost>(
    host: &mut T,
    target: &PaintTarget,
    image: ImagePaint,
    ids: &[NodeId],
    cx: &mut Context<T>,
) {
    let mut paint = target.paint.clone();
    paint.kind = PaintKind::Image(image);
    write_paint(host, target, paint, ids, cx);
}

/// Write one paint back through the picker's write path.
fn write_paint<T: ColorHost>(
    host: &mut T,
    target: &PaintTarget,
    paint: Paint,
    ids: &[NodeId],
    cx: &mut Context<T>,
) {
    write_paint_at(host, target.slot, target.index, paint, ids, cx);
}

/// Write one paint of a list back through the picker's write path, by place.
fn write_paint_at<T: ColorHost>(
    host: &mut T,
    slot: PaintSlot,
    index: usize,
    paint: Paint,
    ids: &[NodeId],
    cx: &mut Context<T>,
) {
    host.run_color_action(
        ColorAction::SetPaint {
            slot,
            ids: ids.to_vec(),
            index,
            paint,
        },
        cx,
    );
}

/// The label a scale mode shows.
fn scale_label(mode: ImageScaleMode) -> &'static str {
    match mode {
        ImageScaleMode::Fill => "Fill",
        ImageScaleMode::Fit => "Fit",
        ImageScaleMode::Crop => "Crop",
        ImageScaleMode::Tile => "Tile",
    }
}

/// A short stable name for a scale mode, used for element ids.
fn scale_slug(mode: ImageScaleMode) -> &'static str {
    match mode {
        ImageScaleMode::Fill => "fill",
        ImageScaleMode::Fit => "fit",
        ImageScaleMode::Crop => "crop",
        ImageScaleMode::Tile => "tile",
    }
}

/// Every scale mode, in the order the menu offers them.
const SCALE_MODES: [ImageScaleMode; 4] = [
    ImageScaleMode::Fill,
    ImageScaleMode::Fit,
    ImageScaleMode::Crop,
    ImageScaleMode::Tile,
];

/// One entry of an image menu: a label, whether it is the current value, and
/// what choosing it does.
fn image_menu_item<T: ColorHost>(
    id: String,
    label: String,
    chosen: bool,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let selector = id.clone();
    div()
        .id(SharedString::from(id))
        .debug_selector(move || selector.clone())
        .px(px(6.0))
        .py(px(4.0))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(if chosen {
            theme::tokens_now().accent
        } else {
            theme::tokens_now().text_secondary
        }))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(label)
        .on_click(cx.listener(move |host, _event, _window, cx| on_click(host, cx)))
}

/// The image's scale mode, and the button that turns it by a quarter.
fn scale_row<T: ColorHost>(
    model: &ColorPickerModel,
    target: &PaintTarget,
    image: &ImagePaint,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let open = state.borrow().image_menu == Some(ImageMenu::Scale);
    let toggling = state.clone();
    let trigger = div()
        .id("color-picker-image-scale")
        .debug_selector(|| "color-picker-image-scale".to_owned())
        .min_w(px(64.0))
        .px(px(6.0))
        .py(px(5.0))
        .rounded_sm()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(scale_label(image.scale_mode))
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            let mut state = toggling.borrow_mut();
            state.image_menu = if state.image_menu == Some(ImageMenu::Scale) {
                None
            } else {
                Some(ImageMenu::Scale)
            };
            drop(state);
            cx.notify();
        }));
    let rotating = {
        let target = target.clone();
        let ids = model.ids.clone();
        div()
            .id("color-picker-image-rotate")
            .debug_selector(|| "color-picker-image-rotate".to_owned())
            .px(px(6.0))
            .py(px(3.0))
            .rounded_sm()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("↻")
            .on_click(cx.listener(move |host, _event, _window, cx| {
                let Some(mut image) = target.image().cloned() else {
                    return;
                };
                image.rotation = (image.rotation + 1) % 4;
                // A crop is placed for the picture it was drawn on: a turned
                // picture starts from the fill placement again.
                if image.scale_mode == ImageScaleMode::Crop {
                    image.crop = None;
                }
                write_image(host, &target, image, &ids, cx);
            }))
    };
    let mut column = div().flex().flex_col().gap_1().child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(trigger)
            .child(rotating),
    );
    if open {
        let mut menu = div()
            .flex()
            .flex_col()
            .gap_1()
            .p(px(5.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::tokens_now().border));
        for mode in SCALE_MODES {
            let choosing = state.clone();
            let target = target.clone();
            let ids = model.ids.clone();
            let image = image.clone();
            let chosen = image.scale_mode == mode;
            menu = menu.child(image_menu_item::<T>(
                format!("color-picker-image-scale-{}", scale_slug(mode)),
                scale_label(mode).to_owned(),
                chosen,
                move |host, cx| {
                    choosing.borrow_mut().image_menu = None;
                    let mut next = image.clone();
                    next.scale_mode = mode;
                    write_image(host, &target, next, &ids, cx);
                    cx.notify();
                },
                cx,
            ));
        }
        column = column.child(menu);
    }
    column.into_any_element()
}

/// The image's own colour profile: where its colours came from.
fn profile_row(target: &ImageTarget) -> impl IntoElement {
    let source = match target.profile.as_deref() {
        None => "Unknown — treated as sRGB".to_owned(),
        Some("") => "Embedded profile".to_owned(),
        Some(name) => name.to_owned(),
    };
    div()
        .id("color-picker-image-profile")
        .debug_selector(|| "color-picker-image-profile".to_owned())
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(format!("Color profile: {source}"))
}

/// The name the presets menu shows for a set of adjustments.
fn preset_name(filters: &ImageFilters, saved: &[(String, ImageFilters)]) -> String {
    let current = *filters;
    for (id, label, preset) in ImageFilters::PRESETS.iter() {
        if *id != "reset" && preset.in_model(current.model) == current {
            return (*label).to_owned();
        }
    }
    for (name, preset) in saved {
        if preset.in_model(current.model) == current {
            return name.clone();
        }
    }
    if current.is_identity() {
        "No preset".to_owned()
    } else {
        "Custom".to_owned()
    }
}

/// The adjustment presets: the menu, Reset, and the name field while a preset
/// is being saved.
fn presets_row<T: ColorHost>(
    model: &ColorPickerModel,
    target: &PaintTarget,
    image: &ImagePaint,
    settings: &ImageTarget,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let open = state.borrow().image_menu == Some(ImageMenu::Presets);
    let toggling = state.clone();
    let trigger = div()
        .id("color-picker-image-preset")
        .debug_selector(|| "color-picker-image-preset".to_owned())
        .min_w(px(80.0))
        .px(px(6.0))
        .py(px(5.0))
        .rounded_sm()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(preset_name(&image.filters, &settings.presets))
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            let mut state = toggling.borrow_mut();
            state.image_menu = if state.image_menu == Some(ImageMenu::Presets) {
                None
            } else {
                Some(ImageMenu::Presets)
            };
            drop(state);
            cx.notify();
        }));
    let resetting = {
        let target = target.clone();
        let ids = model.ids.clone();
        let image = image.clone();
        div()
            .id("color-picker-image-reset")
            .debug_selector(|| "color-picker-image-reset".to_owned())
            .px(px(6.0))
            .py(px(3.0))
            .rounded_sm()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .cursor_pointer()
            .child("Reset")
            .on_click(cx.listener(move |host, _event, _window, cx| {
                let mut next = image.clone();
                next.filters = ImageFilters::NONE.in_model(next.filters.model);
                write_image(host, &target, next, &ids, cx);
            }))
    };
    let mut column = div().flex().flex_col().gap_1().child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(trigger)
            .child(resetting),
    );
    if open {
        let mut menu = div()
            .flex()
            .flex_col()
            .gap_1()
            .p(px(5.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().bg))
            .border_1()
            .border_color(rgb(theme::tokens_now().border));
        for (id, label, filters) in ImageFilters::PRESETS.iter() {
            // Reset is the button beside the menu, not an entry in it.
            if *id == "reset" {
                continue;
            }
            let choosing = state.clone();
            let target = target.clone();
            let ids = model.ids.clone();
            let image = image.clone();
            let filters = *filters;
            let chosen = filters.in_model(image.filters.model) == image.filters;
            menu = menu.child(image_menu_item::<T>(
                format!("color-picker-image-preset-{id}"),
                (*label).to_owned(),
                chosen,
                move |host, cx| {
                    choosing.borrow_mut().image_menu = None;
                    let mut next = image.clone();
                    next.filters = filters.in_model(next.filters.model);
                    write_image(host, &target, next, &ids, cx);
                    cx.notify();
                },
                cx,
            ));
        }
        for (name, filters) in settings.presets.clone() {
            let choosing = state.clone();
            let target = target.clone();
            let ids = model.ids.clone();
            let image = image.clone();
            let chosen = filters.in_model(image.filters.model) == image.filters;
            let deleting = name.clone();
            let item_id = format!("color-picker-image-preset-saved-{name}");
            let delete_id = format!("{item_id}-delete");
            let delete_selector = delete_id.clone();
            menu = menu.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(image_menu_item::<T>(
                        item_id,
                        name,
                        chosen,
                        move |host, cx| {
                            choosing.borrow_mut().image_menu = None;
                            let mut next = image.clone();
                            next.filters = filters.in_model(next.filters.model);
                            write_image(host, &target, next, &ids, cx);
                            cx.notify();
                        },
                        cx,
                    ))
                    .child(
                        div()
                            .id(SharedString::from(delete_id))
                            .debug_selector(move || delete_selector.clone())
                            .px(px(4.0))
                            .rounded_sm()
                            .text_xs()
                            .text_color(rgb(theme::tokens_now().text_tertiary))
                            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                            .cursor_pointer()
                            .child("✕")
                            .on_click(cx.listener(move |host, _event, _window, cx| {
                                host.run_color_action(
                                    ColorAction::DeleteImagePreset {
                                        name: deleting.clone(),
                                    },
                                    cx,
                                );
                            })),
                    ),
            );
        }
        let naming = state.clone();
        let filters = image.filters;
        let saved = settings.presets.len();
        menu = menu.child(image_menu_item::<T>(
            "color-picker-image-preset-save".to_owned(),
            "Save as preset…".to_owned(),
            false,
            move |_host, cx| {
                let mut state = naming.borrow_mut();
                state.image_menu = None;
                state.preset = Some(PresetDraft {
                    text: format!("Preset {}", saved + 1),
                    select_all: true,
                    filters,
                });
                drop(state);
                cx.notify();
            },
            cx,
        ));
        column = column.child(menu);
    }
    let draft = state.borrow().preset.clone();
    if let Some(draft) = draft {
        column = column.child(preset_name_row(draft, state, cx));
    }
    column.into_any_element()
}

/// The field a preset's name is typed into, and the button that saves it.
///
/// The text is edited by the picker's key handler, like the colour fields:
/// this draws the buffer and takes the clicks, and Enter or Save commits it.
fn preset_name_row<T: ColorHost>(
    draft: PresetDraft,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let selecting = state.clone();
    let saving = state.clone();
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .id("color-picker-image-preset-name")
                .debug_selector(|| "color-picker-image-preset-name".to_owned())
                .min_w(px(96.0))
                .px(px(6.0))
                .py(px(5.0))
                .rounded_sm()
                .bg(rgb(theme::tokens_now().bg))
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .cursor_text()
                .child(draft.text)
                .on_click(cx.listener(move |_host, _event, _window, cx| {
                    if let Some(draft) = selecting.borrow_mut().preset.as_mut() {
                        draft.select_all = true;
                    }
                    cx.notify();
                })),
        )
        .child(
            div()
                .id("color-picker-image-preset-save-button")
                .debug_selector(|| "color-picker-image-preset-save-button".to_owned())
                .px(px(6.0))
                .py(px(3.0))
                .rounded_sm()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .cursor_pointer()
                .child("Save")
                .on_click(cx.listener(move |host, _event, _window, cx| {
                    // Read the name before taking the draft: an empty name must
                    // leave the field open so it can be corrected.
                    let name = saving
                        .borrow()
                        .preset
                        .as_ref()
                        .map(|draft| draft.text.trim().to_owned())
                        .unwrap_or_default();
                    if name.is_empty() {
                        return;
                    }
                    let Some(draft) = saving.borrow_mut().preset.take() else {
                        return;
                    };
                    host.run_color_action(
                        ColorAction::SaveImagePreset {
                            name,
                            filters: draft.filters,
                        },
                        cx,
                    );
                    cx.notify();
                })),
        )
}

/// One image adjustment: its label, a track a click sets, and its value.
fn filter_row<T: ColorHost>(
    model: &ColorPickerModel,
    target: &PaintTarget,
    image: &ImagePaint,
    filter: ImageFilter,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let value = filter.value(image.filters);
    // The track is -1 at its left edge and 1 at its right.
    let at = ((value.clamp(-1.0, 1.0) + 1.0) / 2.0).clamp(0.0, 1.0);
    let recorded: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let writer = recorded.clone();
    let reader = recorded.clone();
    let target = target.clone();
    let ids = model.ids.clone();
    let selector = format!("color-picker-image-filter-{}", filter.slug());
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(72.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(filter.label()),
        )
        .child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .relative()
                .flex_1()
                .h(px(8.0))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |host, event: &gpui::MouseDownEvent, _window, cx| {
                        let Some(bounds) = *reader.borrow() else {
                            return;
                        };
                        let t = ((event.position.x - bounds.origin.x) / bounds.size.width)
                            .clamp(0.0, 1.0);
                        let Some(mut image) = target.image().cloned() else {
                            return;
                        };
                        filter.set(&mut image.filters, t * 2.0 - 1.0);
                        write_image(host, &target, image, &ids, cx);
                    }),
                )
                .child(
                    canvas(
                        |_bounds, _window, _cx| {},
                        move |bounds, _prepaint, window, _cx| {
                            *writer.borrow_mut() = Some(bounds);
                            paint_filter_track(window, bounds, at);
                        },
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
        .child(
            div()
                .w(px(36.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(format!("{value:+.2}")),
        )
}

/// One painted band of a control's track.
fn track_quad(bounds: Bounds<Pixels>, color: Hsla) -> PaintQuad {
    PaintQuad {
        bounds,
        corner_radii: Corners::all(px(2.0)),
        background: color.into(),
        border_widths: Default::default(),
        border_color: gpui::transparent_black(),
        border_style: Default::default(),
    }
}

/// Paint one filter's track: the rail, and the part from the middle to the
/// value, so a neutral adjustment shows nothing.
fn paint_filter_track(window: &mut Window, bounds: Bounds<Pixels>, at: f32) {
    window.paint_quad(track_quad(bounds, Hsla::from(rgb(theme::BORDER_SOFT))));
    let (low, high) = if at >= 0.5 { (0.5, at) } else { (at, 0.5) };
    let width = f32::from(bounds.size.width) * (high - low);
    if width <= 0.0 {
        return;
    }
    let origin = point(
        bounds.origin.x + px(f32::from(bounds.size.width) * low),
        bounds.origin.y,
    );
    window.paint_quad(track_quad(
        Bounds {
            origin,
            size: size(px(width), bounds.size.height),
        },
        Hsla::from(rgb(theme::tokens_now().accent)),
    ));
}

/// Paint one level's track: the rail, and the part from the left to the value.
fn paint_level_track(window: &mut Window, bounds: Bounds<Pixels>, at: f32) {
    window.paint_quad(track_quad(bounds, Hsla::from(rgb(theme::BORDER_SOFT))));
    let width = f32::from(bounds.size.width) * at.clamp(0.0, 1.0);
    if width <= 0.0 {
        return;
    }
    window.paint_quad(track_quad(
        Bounds {
            origin: bounds.origin,
            size: size(px(width), bounds.size.height),
        },
        Hsla::from(rgb(theme::tokens_now().accent)),
    ));
}

// ═══════════════════════════════════════════════════════════════════════════
// The gradient's controls
// ═══════════════════════════════════════════════════════════════════════════

/// The height of the gradient stop bar.
const GRADIENT_BAR: f32 = 20.0;

/// The number of colour bands the bar is painted with: the reference's 24.
const GRADIENT_BANDS: usize = 24;

/// How near a press has to be to a stop, in bar widths, to take it.
const STOP_REACH: f32 = 0.04;

/// A gradient's stops: the bar, the stop actions and the selected stop.
///
/// The reference's order: the bar (a press on a stop takes it, a press between
/// stops adds one there, a drag moves it), then Remove stop / Flip / Rotate
/// 90°, then the selected stop's colour. The colour is a readout here: the
/// picker's colour controls edit a paint's colour, and editing a stop's colour
/// would be a different write, through the paint, which is the bar's own path.
fn gradient_controls<T: ColorHost>(
    model: &ColorPickerModel,
    gradient: &Gradient,
    areas: &DragAreas,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some(target) = model.paint.clone() else {
        return div().into_any_element();
    };
    let selected = state
        .borrow()
        .gradient_stop
        .min(gradient.stops.len().saturating_sub(1));
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(gradient_bar(
            model,
            &target,
            gradient,
            selected,
            areas,
            state.clone(),
            cx,
        ))
        .child(gradient_actions(
            model, &target, gradient, selected, state, cx,
        ))
        .child(gradient_readout(gradient, selected))
        .into_any_element()
}

/// The stops' bar: the gradient itself, a marker per stop, and the press and
/// drag that take and move them.
fn gradient_bar<T: ColorHost>(
    model: &ColorPickerModel,
    target: &PaintTarget,
    gradient: &Gradient,
    selected: usize,
    areas: &DragAreas,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let recorded = areas.gradient.clone();
    let writer = recorded.clone();
    let reader = recorded.clone();
    let painting = gradient.clone();
    let target = target.clone();
    let ids = model.ids.clone();
    div()
        .id("color-picker-gradient-bar")
        .debug_selector(|| "color-picker-gradient-bar".to_owned())
        .relative()
        .h(px(GRADIENT_BAR))
        .rounded_sm()
        .overflow_hidden()
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |host, event: &gpui::MouseDownEvent, _window, cx| {
                let Some(bounds) = bounds_of(&reader) else {
                    return;
                };
                let at = ((event.position.x - bounds.origin.x) / bounds.size.width).clamp(0.0, 1.0);
                let mut paint = target.paint.clone();
                let PaintKind::Gradient(mut gradient) = paint.kind.clone() else {
                    return;
                };
                // The nearest stop within reach is the one pressed; a press
                // anywhere else on the bar adds a stop there, as the
                // reference does.
                let nearest = gradient
                    .stops
                    .iter()
                    .enumerate()
                    .map(|(index, stop)| (index, (stop.position - at).abs()))
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .filter(|(_, distance)| *distance <= STOP_REACH)
                    .map(|(index, _)| index);
                host.begin_color_gesture("Color", cx);
                let stop = match nearest {
                    Some(index) => index,
                    None => {
                        let color = gradient.sample(at);
                        gradient.stops.push(ColorStop {
                            position: at,
                            color,
                        });
                        paint.kind = PaintKind::Gradient(gradient.clone());
                        write_paint(host, &target, paint.clone(), &ids, cx);
                        gradient.stops.len() - 1
                    }
                };
                let mut state = state.borrow_mut();
                state.gradient_stop = stop;
                state.gradient_drag = Some(GradientDrag {
                    stop,
                    slot: target.slot,
                    index: target.index,
                    paint,
                });
                drop(state);
                cx.notify();
            }),
        )
        .child(
            canvas(
                |_bounds, _window, _cx| {},
                move |bounds, _prepaint, window, _cx| {
                    *writer.borrow_mut() = Some(bounds);
                    paint_gradient_bar(window, bounds, &painting, selected);
                },
            )
            .absolute()
            .inset_0(),
        )
}

/// Paint a gradient's bar and its stop markers.
fn paint_gradient_bar(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    gradient: &Gradient,
    selected: usize,
) {
    for band in 0..GRADIENT_BANDS {
        let low = band as f32 / GRADIENT_BANDS as f32;
        let high = (band + 1) as f32 / GRADIENT_BANDS as f32;
        let color = gradient.sample((low + high) / 2.0);
        let segment = Bounds {
            origin: point(
                bounds.origin.x + px(f32::from(bounds.size.width) * low),
                bounds.origin.y,
            ),
            // A half point of overlap, so two neighbouring bands cannot leave
            // a hairline between them.
            size: size(
                px(f32::from(bounds.size.width) * (high - low) + 0.5),
                bounds.size.height,
            ),
        };
        window.paint_quad(PaintQuad {
            bounds: segment,
            corner_radii: Corners::all(px(0.0)),
            background: gpui_color(color).into(),
            border_widths: Default::default(),
            border_color: gpui::transparent_black(),
            border_style: Default::default(),
        });
    }
    // A marker per stop, in its own colour, ringed when it is selected.
    for (index, stop) in gradient.stops.iter().enumerate() {
        let x = bounds.origin.x + px(f32::from(bounds.size.width) * stop.position.clamp(0.0, 1.0));
        let marker = Bounds {
            origin: point(x - px(4.0), bounds.origin.y),
            size: size(px(8.0), bounds.size.height),
        };
        window.paint_quad(PaintQuad {
            bounds: marker,
            corner_radii: Corners::all(px(2.0)),
            background: gpui_color(stop.color).into(),
            border_widths: Edges::all(px(if index == selected { 2.0 } else { 1.0 })),
            border_color: if index == selected {
                gpui::white()
            } else {
                gpui::black()
            },
            border_style: Default::default(),
        });
    }
}

/// The stop actions, in the reference's order: remove, flip, rotate.
fn gradient_actions<T: ColorHost>(
    model: &ColorPickerModel,
    target: &PaintTarget,
    gradient: &Gradient,
    selected: usize,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let removing = {
        let target = target.clone();
        let ids = model.ids.clone();
        let gradient = gradient.clone();
        let clearing = state;
        gradient_action(
            "color-picker-gradient-remove",
            "Remove stop",
            move |host, cx| {
                // The last two stops stay: a gradient needs two.
                if gradient.stops.len() <= 2 {
                    return;
                }
                let mut next = gradient.clone();
                let selected = selected.min(next.stops.len() - 1);
                next.stops.remove(selected);
                clearing.borrow_mut().gradient_stop = 0;
                let mut paint = target.paint.clone();
                paint.kind = PaintKind::Gradient(next);
                write_paint(host, &target, paint, &ids, cx);
            },
            cx,
        )
    };
    let flipping = {
        let target = target.clone();
        let ids = model.ids.clone();
        let gradient = gradient.clone();
        gradient_action(
            "color-picker-gradient-flip",
            "Flip",
            move |host, cx| {
                let mut next = gradient.clone();
                for stop in &mut next.stops {
                    stop.position = 1.0 - stop.position;
                }
                let mut paint = target.paint.clone();
                paint.kind = PaintKind::Gradient(next);
                write_paint(host, &target, paint, &ids, cx);
            },
            cx,
        )
    };
    let rotating = {
        let target = target.clone();
        let ids = model.ids.clone();
        let gradient = gradient.clone();
        gradient_action(
            "color-picker-gradient-rotate",
            "Rotate 90°",
            move |host, cx| {
                let mut next = gradient.clone();
                next.rotate_90();
                let mut paint = target.paint.clone();
                paint.kind = PaintKind::Gradient(next);
                write_paint(host, &target, paint, &ids, cx);
            },
            cx,
        )
    };
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(removing)
        .child(flipping)
        .child(rotating)
}

/// One button of the gradient's action row.
fn gradient_action<T: ColorHost>(
    id: &'static str,
    label: &'static str,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .px(px(6.0))
        .py(px(3.0))
        .rounded_sm()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .cursor_pointer()
        .child(label)
        .on_click(cx.listener(move |host, _event, _window, cx| on_click(host, cx)))
}

/// The selected stop, as the reference's field names it.
fn gradient_readout(gradient: &Gradient, selected: usize) -> impl IntoElement {
    let (swatch, text) = match gradient.stops.get(selected) {
        Some(stop) => (
            rgba_u32(stop.color),
            format!("Stop {}  {}", selected + 1, stop.color.to_hex()),
        ),
        None => (0, "No stop".to_owned()),
    };
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .size(px(14.0))
                .rounded_sm()
                .border_1()
                .border_color(rgb(theme::tokens_now().border))
                .bg(rgba(swatch)),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(text),
        )
}

// ═══════════════════════════════════════════════════════════════════════════
// The pattern's controls
// ═══════════════════════════════════════════════════════════════════════════

/// The pattern paint's controls, in the reference's order: its source, its
/// tile type and alignment, its scale and its spacing.
///
/// The reference's number fields are tracks here: GPUI has no number field,
/// and a click on a track sets one value, the way the image adjustments do.
fn pattern_controls<T: ColorHost>(
    model: &ColorPickerModel,
    pattern: &PatternPaint,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some(target) = model.paint.clone() else {
        return div().into_any_element();
    };
    let Some(settings) = model.pattern.clone() else {
        return div().into_any_element();
    };
    let (low, high) = PatternPaint::SCALE_RANGE;
    let scale_at = {
        let scale = pattern.scale.clamp(low, high);
        ((scale.ln() - low.ln()) / (high.ln() - low.ln())) as f32
    };
    let max = PatternPaint::MAX_SPACING;
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(pattern_source_row(
            model,
            &target,
            pattern,
            &settings,
            state.clone(),
            cx,
        ))
        .child(pattern_tile_row(model, &target, pattern, state.clone(), cx))
        .child(pattern_field(
            &target,
            &model.ids,
            "Scale",
            "scale",
            scale_at,
            format!("{}%", (pattern.scale * 100.0).round()),
            move |pattern, at| {
                pattern.scale = (low * (high / low).powf(f64::from(at))).clamp(low, high);
            },
            cx,
        ))
        .child(pattern_field(
            &target,
            &model.ids,
            "Spacing X",
            "spacing-x",
            (pattern.spacing.0 / max).clamp(0.0, 1.0) as f32,
            format!("{}", pattern.spacing.0.round()),
            move |pattern, at| {
                pattern.spacing.0 = (f64::from(at) * max).clamp(0.0, max);
            },
            cx,
        ))
        .child(pattern_field(
            &target,
            &model.ids,
            "Spacing Y",
            "spacing-y",
            (pattern.spacing.1 / max).clamp(0.0, 1.0) as f32,
            format!("{}", pattern.spacing.1.round()),
            move |pattern, at| {
                pattern.spacing.1 = (f64::from(at) * max).clamp(0.0, max);
            },
            cx,
        ))
        .into_any_element()
}

/// The pattern's source: the layer it tiles.
fn pattern_source_row<T: ColorHost>(
    model: &ColorPickerModel,
    target: &PaintTarget,
    pattern: &PatternPaint,
    settings: &PatternTarget,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let current = settings
        .sources
        .iter()
        .find(|(id, _)| id.0 == pattern.source)
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| "Missing layer".to_owned());
    let open = state.borrow().image_menu == Some(ImageMenu::Source);
    let mut column = div().flex().flex_col().gap_1().child(dropdown_trigger(
        "color-picker-pattern-source",
        current,
        120.0,
        ImageMenu::Source,
        state.clone(),
        cx,
    ));
    if open {
        let mut menu = menu_box();
        if settings.sources.is_empty() {
            menu = menu.child(small_note("No layer to tile"));
        }
        for (id, name) in settings.sources.clone() {
            let choosing = state.clone();
            let target = target.clone();
            let ids = model.ids.clone();
            let pattern = pattern.clone();
            let chosen = id.0 == pattern.source;
            menu = menu.child(image_menu_item::<T>(
                format!("color-picker-pattern-source-{}", id.0),
                name,
                chosen,
                move |host, cx| {
                    choosing.borrow_mut().image_menu = None;
                    let mut next = pattern.clone();
                    next.source = id.0;
                    let mut paint = target.paint.clone();
                    paint.kind = PaintKind::Pattern(next);
                    write_paint(host, &target, paint, &ids, cx);
                    cx.notify();
                },
                cx,
            ));
        }
        column = column.child(menu);
    }
    column.into_any_element()
}

/// The pattern's tile type and alignment.
fn pattern_tile_row<T: ColorHost>(
    model: &ColorPickerModel,
    target: &PaintTarget,
    pattern: &PatternPaint,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let open_tile = state.borrow().image_menu == Some(ImageMenu::Tile);
    let open_align = state.borrow().image_menu == Some(ImageMenu::Align);
    let mut tile_column = div().flex().flex_col().gap_1().child(dropdown_trigger(
        "color-picker-pattern-tile",
        tile_label(pattern.tile).to_owned(),
        110.0,
        ImageMenu::Tile,
        state.clone(),
        cx,
    ));
    if open_tile {
        let mut menu = menu_box();
        for (label, value) in [
            ("Grid", PatternTile::Grid),
            ("Horizontal hex", PatternTile::HorizontalHex),
            ("Vertical hex", PatternTile::VerticalHex),
        ] {
            let choosing = state.clone();
            let target = target.clone();
            let ids = model.ids.clone();
            let pattern = pattern.clone();
            let slug = label.to_lowercase().replace(' ', "-");
            menu = menu.child(image_menu_item::<T>(
                format!("color-picker-pattern-tile-{slug}"),
                label.to_owned(),
                pattern.tile == value,
                move |host, cx| {
                    choosing.borrow_mut().image_menu = None;
                    let mut next = pattern.clone();
                    next.tile = value;
                    let mut paint = target.paint.clone();
                    paint.kind = PaintKind::Pattern(next);
                    write_paint(host, &target, paint, &ids, cx);
                    cx.notify();
                },
                cx,
            ));
        }
        tile_column = tile_column.child(menu);
    }
    let mut align_column = div().flex().flex_col().gap_1().child(dropdown_trigger(
        "color-picker-pattern-align",
        align_label(pattern.align).to_owned(),
        80.0,
        ImageMenu::Align,
        state.clone(),
        cx,
    ));
    if open_align {
        let mut menu = menu_box();
        for (label, value) in [
            ("Start", PatternAlign::Start),
            ("Center", PatternAlign::Center),
            ("End", PatternAlign::End),
        ] {
            let choosing = state.clone();
            let target = target.clone();
            let ids = model.ids.clone();
            let pattern = pattern.clone();
            let slug = label.to_lowercase();
            menu = menu.child(image_menu_item::<T>(
                format!("color-picker-pattern-align-{slug}"),
                label.to_owned(),
                pattern.align == value,
                move |host, cx| {
                    choosing.borrow_mut().image_menu = None;
                    let mut next = pattern.clone();
                    next.align = value;
                    let mut paint = target.paint.clone();
                    paint.kind = PaintKind::Pattern(next);
                    write_paint(host, &target, paint, &ids, cx);
                    cx.notify();
                },
                cx,
            ));
        }
        align_column = align_column.child(menu);
    }
    div()
        .flex()
        .items_start()
        .gap_2()
        .child(tile_column)
        .child(align_column)
        .into_any_element()
}

/// One of the pattern's numbers: its label, a track a click sets, and its
/// value.
#[expect(
    clippy::too_many_arguments,
    reason = "the field's parts are independent inputs of one widget"
)]
fn pattern_field<T: ColorHost>(
    target: &PaintTarget,
    ids: &[NodeId],
    label: &'static str,
    slug: &'static str,
    at: f32,
    shown: String,
    apply: impl Fn(&mut PatternPaint, f32) + 'static,
    cx: &mut Context<T>,
) -> impl IntoElement {
    let recorded: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
    let writer = recorded.clone();
    let reader = recorded.clone();
    let target = target.clone();
    let ids = ids.to_vec();
    let selector = format!("color-picker-pattern-{slug}");
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .w(px(72.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(label),
        )
        .child(
            div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector.clone())
                .relative()
                .flex_1()
                .h(px(8.0))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |host, event: &gpui::MouseDownEvent, _window, cx| {
                        let Some(bounds) = *reader.borrow() else {
                            return;
                        };
                        let at = ((event.position.x - bounds.origin.x) / bounds.size.width)
                            .clamp(0.0, 1.0);
                        let mut paint = target.paint.clone();
                        let PaintKind::Pattern(mut pattern) = paint.kind.clone() else {
                            return;
                        };
                        apply(&mut pattern, at);
                        paint.kind = PaintKind::Pattern(pattern);
                        write_paint(host, &target, paint, &ids, cx);
                    }),
                )
                .child(
                    canvas(
                        |_bounds, _window, _cx| {},
                        move |bounds, _prepaint, window, _cx| {
                            *writer.borrow_mut() = Some(bounds);
                            paint_level_track(window, bounds, at);
                        },
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
        .child(
            div()
                .w(px(44.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(shown),
        )
}

/// The label a tile type shows.
fn tile_label(tile: PatternTile) -> &'static str {
    match tile {
        PatternTile::Grid => "Grid",
        PatternTile::HorizontalHex => "Horizontal hex",
        PatternTile::VerticalHex => "Vertical hex",
    }
}

/// The label an alignment shows.
fn align_label(align: PatternAlign) -> &'static str {
    match align {
        PatternAlign::Start => "Start",
        PatternAlign::Center => "Center",
        PatternAlign::End => "End",
    }
}

/// A dropdown's trigger: the current value, and a press that opens `menu`.
fn dropdown_trigger<T: ColorHost>(
    id: &'static str,
    label: String,
    width: f32,
    menu: ImageMenu,
    state: Rc<RefCell<ColorPickerState>>,
    cx: &mut Context<T>,
) -> impl IntoElement {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .min_w(px(width))
        .px(px(6.0))
        .py(px(5.0))
        .rounded_sm()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(label)
        .on_click(cx.listener(move |_host, _event, _window, cx| {
            let mut state = state.borrow_mut();
            state.image_menu = if state.image_menu == Some(menu) {
                None
            } else {
                Some(menu)
            };
            drop(state);
            cx.notify();
        }))
}

/// The box a dropdown's list sits in.
fn menu_box() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .p(px(5.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
}

/// A muted line in a menu.
fn small_note(text: &'static str) -> impl IntoElement {
    div()
        .px(px(6.0))
        .py(px(4.0))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::color::{ImageFilterModel, ImageScaleMode};
    use figcraft_doc::{NodeKind, TextData};
    use gpui::{
        point, size, Entity, IntoElement, Modifiers, TestAppContext, VisualTestContext, Window,
    };

    /// A document with one rectangle on it, painted with a colour.
    fn document_with_a_filled_rectangle() -> (Document, NodeId) {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let id = doc
            .create(
                page,
                NodeKind::Rectangle,
                "Rectangle",
                0.0,
                0.0,
                100.0,
                100.0,
            )
            .expect("a rectangle");
        doc.get_mut(id).expect("the layer").fills =
            vec![Paint::solid(EngineColor::from_rgb8_const(0x33, 0x66, 0x99))];
        (doc, id)
    }

    /// A document with two rectangles painted with different colours.
    fn document_with_two_colours() -> (Document, NodeId, NodeId) {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let first = doc
            .create(page, NodeKind::Rectangle, "First", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        let second = doc
            .create(page, NodeKind::Rectangle, "Second", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        doc.get_mut(first).expect("the layer").fills =
            vec![Paint::solid(EngineColor::from_rgb8_const(0x33, 0x66, 0x99))];
        doc.get_mut(second).expect("the layer").fills =
            vec![Paint::solid(EngineColor::from_rgb8_const(0x99, 0x66, 0x33))];
        (doc, first, second)
    }

    /// A document with one rectangle painted with an image.
    fn document_with_an_image() -> (Document, NodeId) {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let id = doc
            .create(page, NodeKind::Rectangle, "Image", 0.0, 0.0, 100.0, 100.0)
            .expect("a rectangle");
        doc.get_mut(id).expect("the layer").fills =
            vec![Paint::image("hash", ImageScaleMode::Fill)];
        (doc, id)
    }

    /// A document with one rectangle painted with a two-stop gradient.
    fn document_with_a_gradient() -> (Document, NodeId) {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let id = doc
            .create(
                page,
                NodeKind::Rectangle,
                "Gradient",
                0.0,
                0.0,
                100.0,
                100.0,
            )
            .expect("a rectangle");
        let mut gradient = Gradient::default_for(
            GradientKind::Linear,
            EngineColor::from_rgb8_const(0xFF, 0x00, 0x00),
        );
        gradient.stops = vec![
            ColorStop {
                position: 0.25,
                color: EngineColor::from_rgb8_const(0xFF, 0x00, 0x00),
            },
            ColorStop {
                position: 0.75,
                color: EngineColor::from_rgb8_const(0x00, 0x00, 0xFF),
            },
        ];
        doc.get_mut(id).expect("the layer").fills = vec![Paint::gradient(gradient)];
        (doc, id)
    }

    /// A document with one rectangle painted with a pattern of another.
    fn document_with_a_pattern() -> (Document, NodeId) {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let source = doc
            .create(page, NodeKind::Rectangle, "Tile", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        let id = doc
            .create(page, NodeKind::Rectangle, "Pattern", 0.0, 0.0, 100.0, 100.0)
            .expect("a rectangle");
        doc.get_mut(id).expect("the layer").fills = vec![Paint::pattern(source.0)];
        (doc, id)
    }

    // ── The image paint ────────────────────────────────────────────────────

    #[test]
    fn an_image_paint_is_read_for_one_layer_and_a_disagreement_reads_as_none() {
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let first = doc
            .create(page, NodeKind::Rectangle, "First", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        let second = doc
            .create(page, NodeKind::Rectangle, "Second", 0.0, 0.0, 10.0, 10.0)
            .expect("a rectangle");
        doc.get_mut(first).expect("the layer").fills =
            vec![Paint::image("first", ImageScaleMode::Fill)];
        doc.get_mut(second).expect("the layer").fills =
            vec![Paint::image("second", ImageScaleMode::Fill)];

        let model = ColorPickerModel::read(&doc, &[first], ColorTarget::Fill, None, &[]);
        let target = model.paint.expect("the layer's paint is read");
        assert_eq!(target.slot, PaintSlot::Fill, "the list it lives in");
        assert_eq!(target.index, 0, "its index in the list");
        assert_eq!(
            target.image().map(|image| image.image.as_str()),
            Some("first"),
            "the image is the layer's"
        );
        assert!(
            model.image.is_some(),
            "the image's own settings are read beside it"
        );

        let model = ColorPickerModel::read(&doc, &[first, second], ColorTarget::Fill, None, &[]);
        assert_eq!(
            model.paint, None,
            "two layers with different images agree on no paint"
        );
        assert_eq!(model.image, None, "and there is no one image to edit");
    }

    #[test]
    fn a_paint_command_is_the_engines_fill_or_stroke_set_with_the_paint() {
        let paint = Paint::image("hash", ImageScaleMode::Fill);
        let (command, params) = ColorAction::SetPaint {
            slot: PaintSlot::Fill,
            ids: vec![NodeId(3)],
            index: 2,
            paint: paint.clone(),
        }
        .command();
        assert_eq!(command, "fill.set");
        assert_eq!(params["ids"], serde_json::json!([3]));
        assert_eq!(params["index"], serde_json::json!(2));
        assert_eq!(params["paint"]["type"], serde_json::json!("image"));
        assert_eq!(params["paint"]["image"], serde_json::json!("hash"));
        assert_eq!(params["paint"]["scale_mode"], serde_json::json!("fill"));

        let (command, _) = ColorAction::SetPaint {
            slot: PaintSlot::Stroke,
            ids: vec![NodeId(3)],
            index: 0,
            paint,
        }
        .command();
        assert_eq!(command, "stroke.set", "a stroke paint is stroke.set");
    }

    #[test]
    fn a_saved_preset_command_is_the_engines_image_save_preset() {
        let filters = ImageFilters {
            exposure: 0.25,
            ..ImageFilters::NONE
        };
        let (command, params) = ColorAction::SaveImagePreset {
            name: "Mine".to_owned(),
            filters,
        }
        .command();
        assert_eq!(command, "image.savePreset");
        assert_eq!(params["name"], serde_json::json!("Mine"));
        assert_eq!(params["filters"]["exposure"], serde_json::json!(0.25));
    }

    #[test]
    fn a_deleted_preset_command_is_the_engines_image_delete_preset() {
        let (command, params) = ColorAction::DeleteImagePreset {
            name: "Mine".to_owned(),
        }
        .command();
        assert_eq!(command, "image.deletePreset");
        assert_eq!(params["name"], serde_json::json!("Mine"));
    }

    #[test]
    fn the_contrast_filter_converts_between_the_panel_and_the_paints_units() {
        // A native paint stores the slider's own value.
        let native = ImageFilters {
            contrast: 0.4,
            ..ImageFilters::NONE
        };
        assert!((ImageFilter::Contrast.value(native) - 0.4).abs() < 1e-6);
        let mut filters = native;
        ImageFilter::Contrast.set(&mut filters, -0.2);
        assert!((filters.contrast + 0.2).abs() < 1e-6);

        // A paint from a binary format stores 30 percent of it, and the field
        // still shows the slider's value.
        let archive = ImageFilters {
            model: ImageFilterModel::DesignArchive,
            contrast: 0.15,
            ..ImageFilters::NONE
        };
        assert!((ImageFilter::Contrast.value(archive) - 0.5).abs() < 1e-6);
        let mut filters = archive;
        ImageFilter::Contrast.set(&mut filters, 0.5);
        assert!((filters.contrast - 0.15).abs() < 1e-6);
        assert_eq!(
            filters.model,
            ImageFilterModel::DesignArchive,
            "the paint keeps its units"
        );
    }

    #[test]
    fn a_preset_name_is_saved_on_enter_and_given_up_on_escape() {
        let filters = ImageFilters {
            exposure: 0.5,
            ..ImageFilters::NONE
        };
        let mut state = ColorPickerState::new();
        state.preset = Some(PresetDraft {
            text: "Mine".to_owned(),
            select_all: true,
            filters,
        });
        assert!(state.is_busy(), "a name being typed holds the keys");
        assert_eq!(
            state.handle_key("enter"),
            Some(ColorAction::SaveImagePreset {
                name: "Mine".to_owned(),
                filters,
            }),
            "Enter saves the name with the adjustments it was opened on"
        );
        assert!(!state.is_busy(), "the draft is finished");

        let mut state = ColorPickerState::new();
        state.preset = Some(PresetDraft {
            text: "Mine".to_owned(),
            select_all: true,
            filters,
        });
        assert_eq!(state.handle_key("escape"), None, "Escape gives the name up");
        assert!(state.preset.is_none());
        assert!(!state.is_busy());

        state.preset = Some(PresetDraft {
            text: "Mine".to_owned(),
            select_all: true,
            filters,
        });
        assert!(state.cancel(), "cancel gives up the name");
        assert!(state.preset.is_none());
    }

    // ── The engine's own spellings ──────────────────────────────────────────

    #[test]
    fn the_colour_reads_back_out_of_the_engines_document() {
        let (doc, id) = document_with_a_filled_rectangle();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        assert_eq!(
            model.color,
            Fold::One(EngineColor::from_rgb8_const(0x33, 0x66, 0x99)),
            "the picker reads the colour the document holds"
        );
        assert_eq!(
            model
                .color
                .value()
                .map(|color| color.to_css_hex())
                .as_deref(),
            Some("#336699")
        );
    }

    #[test]
    fn the_paint_a_layer_has_no_colour_reads_as_not_set() {
        let (mut doc, id) = document_with_a_filled_rectangle();
        doc.get_mut(id).expect("the layer").fills = Vec::new();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        assert_eq!(model.color, Fold::Unset);
        assert_eq!(model.color.word().unwrap_or(""), NOT_SET);
    }

    #[test]
    fn a_selection_that_disagrees_about_the_colour_reads_as_mixed() {
        let (doc, first, second) = document_with_two_colours();
        let model = ColorPickerModel::read(&doc, &[first, second], ColorTarget::Fill, None, &[]);
        assert_eq!(
            model.color,
            Fold::Mixed,
            "two layers with two colours have no agreed colour"
        );
        assert_eq!(model.color.word().unwrap_or(""), MIXED);
        assert!(model.color.is_mixed(), "and the panel says so out loud");
    }

    #[test]
    fn a_disagreement_is_folded_per_property_and_not_over_the_whole_paint() {
        // The two layers disagree about the colour and agree about
        // everything else the picker shows, so the fields that hold a number
        // the layers agree on still have a value.
        let (doc, first, second) = document_with_two_colours();
        let model = ColorPickerModel::read(&doc, &[first, second], ColorTarget::Fill, None, &[]);
        assert!(model.color.is_mixed());
        assert_eq!(
            model.representative,
            Some(EngineColor::from_rgb8_const(0x33, 0x66, 0x99)),
            "the square draws the first colour the selection really has"
        );
    }

    #[test]
    fn a_variable_target_reads_and_writes_its_value() {
        let (mut doc, id) = document_with_a_filled_rectangle();
        let collection = figcraft_doc::Collection {
            id: "c1".to_owned(),
            name: "Theme".to_owned(),
            modes: vec![figcraft_doc::Mode {
                id: "c1/mode1".to_owned(),
                name: "Light".to_owned(),
            }],
            extends: None,
        };
        doc.variables.collections.push(collection);
        doc.variables.variables.push(figcraft_doc::Variable {
            id: "v1".to_owned(),
            name: "color/brand".to_owned(),
            collection: "c1".to_owned(),
            kind: figcraft_doc::VariableType::Color,
            values: std::collections::BTreeMap::from([(
                "c1/mode1".to_owned(),
                VariableValue::Color(EngineColor::from_rgb8_const(0x22, 0x66, 0xcc)),
            )]),
            description: String::new(),
            scopes: None,
            hidden_from_publishing: false,
            extends: None,
            overrides: std::collections::BTreeSet::new(),
            code_syntax: std::collections::BTreeMap::new(),
        });
        let target = ColorTarget::Variable {
            id: "v1".to_owned(),
            mode: "c1/mode1".to_owned(),
        };
        let model = ColorPickerModel::read(&doc, &[id], target.clone(), None, &[]);
        assert_eq!(
            model.working,
            EngineColor::from_rgb8_const(0x22, 0x66, 0xcc),
            "the variable's colour is read from the document"
        );
        let (command, params) = color_command(target, model.working, &[id]);
        assert_eq!(command, "variable.set");
        assert_eq!(params["variable"], serde_json::json!("v1"));
        assert_eq!(params["mode"], serde_json::json!("c1/mode1"));
        assert_eq!(params["value"], serde_json::json!("#2266CC"));
    }

    #[test]
    fn the_page_background_is_written_with_its_own_command() {
        let color = EngineColor::from_rgb8_const(0x1E, 0x1E, 0x1E);
        let (command, params) = color_command(ColorTarget::PageBackground, color, &[]);
        assert_eq!(command, "page.setBackground");
        assert_eq!(params, serde_json::json!({ "color": "#1E1E1E" }));
    }

    #[test]
    fn a_command_for_a_colour_carries_the_engines_own_prop_name_and_spelling() {
        let color = EngineColor::from_rgb8_const(0x33, 0x66, 0x99);
        let (command, params) = color_command(ColorTarget::Fill, color, &[NodeId(3)]);
        assert_eq!(command, "node.set");
        assert_eq!(params["ids"], serde_json::json!([3]));
        assert_eq!(
            params["props"]["fill"],
            serde_json::json!("#336699"),
            "the engine spells a colour as #RRGGBB"
        );

        let (_, params) = color_command(ColorTarget::Stroke, color, &[NodeId(3)]);
        assert_eq!(params["props"]["stroke"], serde_json::json!("#336699"));

        let (_, params) = color_command(ColorTarget::TextColor, color, &[NodeId(3)]);
        assert_eq!(
            params["props"]["textFills"],
            serde_json::json!(["#336699"]),
            "the text's fills are a list of paints"
        );
    }

    #[test]
    fn the_prop_names_the_picker_writes_are_the_engines_own() {
        // Pinned against the engine's own list of `node.set` keys, read out
        // of `spool-cli list-commands --filter node.set --json`. A prop name
        // that drifts is a command the engine refuses.
        let keys = figcraft_engine::cmd::props::KEYS;
        for target in [ColorTarget::Fill, ColorTarget::Stroke] {
            let key = target.prop_key();
            assert!(
                keys.contains(key),
                "`{key}` is not one of the engine's node.set props"
            );
        }
    }

    #[test]
    fn the_engines_own_text_fills_prop_is_the_one_the_picker_writes() {
        // `textFills` is the engine's own name for a text layer's fills, and
        // `node.set` applies it — but the engine's *documented* key list does
        // not name it, so it is pinned by what the engine does with it.
        let mut doc = Document::new("test");
        let page = doc.add_page("Page 1");
        let id = doc
            .create(
                page,
                NodeKind::Text(
                    TextData {
                        characters: "Headline".to_owned(),
                        ..Default::default()
                    }
                    .into(),
                ),
                "Text",
                0.0,
                0.0,
                100.0,
                30.0,
            )
            .expect("a text layer");
        let mut session = figcraft_engine::Session::with_document(doc);
        let color = EngineColor::from_rgb8_const(0x00, 0xFF, 0x00);
        let (command, params) = color_command(ColorTarget::TextColor, color, &[id]);
        assert_eq!(command, "node.set");
        session
            .execute(&command, &params)
            .expect("the engine accepts the command");
        let doc = session.doc().expect("a document");
        let node = doc.node(id).expect("the layer");
        let text = node.kind.text().expect("a text layer");
        let colour = text
            .style
            .fills
            .as_ref()
            .and_then(|paints| paints.first())
            .and_then(|paint| paint.solid_color())
            .expect("the text is painted with the colour");
        assert_eq!(colour.to_hex(), "00FF00");
    }

    #[test]
    fn a_colour_with_an_alpha_is_written_in_the_engines_own_spelling() {
        let color = EngineColor::new(1.0, 0.0, 0.0, 0.5);
        let (_, params) = color_command(ColorTarget::Fill, color, &[NodeId(1)]);
        assert_eq!(
            params["props"]["fill"],
            serde_json::json!("#FF000080"),
            "the engine spells a colour with an alpha as #RRGGBBAA"
        );
    }

    #[test]
    fn the_engine_accepts_the_colour_command_and_holds_the_colour() {
        let (doc, id) = document_with_a_filled_rectangle();
        let mut session = figcraft_engine::Session::with_document(doc);
        let color = EngineColor::from_rgb8_const(0x11, 0x22, 0x33);
        let (command, params) = color_command(ColorTarget::Fill, color, &[id]);
        session
            .execute(&command, &params)
            .expect("the engine accepts the command");
        let doc = session.doc().expect("a document");
        let node = doc.node(id).expect("the layer");
        assert_eq!(
            node.fills[0].solid_color(),
            Some(color),
            "the document holds the colour the picker wrote"
        );
    }

    #[test]
    fn an_alpha_survives_the_round_trip_through_the_engine() {
        let (doc, id) = document_with_a_filled_rectangle();
        let mut session = figcraft_engine::Session::with_document(doc);
        let color = EngineColor::new(1.0, 0.0, 0.0, 0.5);
        let (command, params) = color_command(ColorTarget::Fill, color, &[id]);
        session
            .execute(&command, &params)
            .expect("the engine accepts the command");
        let doc = session.doc().expect("a document");
        let node = doc.node(id).expect("the layer");
        let read = node.fills[0].solid_color().expect("the fill has a colour");
        assert!(
            (read.a - 0.5).abs() < 0.01,
            "the alpha the picker wrote is the alpha the document holds: {}",
            read.a
        );
    }

    // ── The fields ──────────────────────────────────────────────────────────

    #[test]
    fn a_hex_field_keeps_the_current_alpha_unless_the_hex_carries_one() {
        let current = EngineColor::new(1.0, 0.0, 0.0, 0.5);
        let value = field_value(ColorModel::Hex, ColorField::Hex, "00FF00", current)
            .expect("a hex is a colour");
        assert_eq!(value.to_hex(), "00FF00");
        assert!(
            (value.a - 0.5).abs() < 0.01,
            "a hex without an alpha keeps the colour's own"
        );
    }

    #[test]
    fn a_css_field_reads_a_css_colour() {
        let current = EngineColor::from_rgb8_const(0, 0, 0);
        let value = field_value(
            ColorModel::Css,
            ColorField::Css,
            "rgba(255, 0, 0, 0.25)",
            current,
        )
        .expect("a css colour is a colour");
        assert_eq!(value.to_hex(), "FF0000");
        assert!((value.a - 0.25).abs() < 0.01);
    }

    #[test]
    fn an_alpha_field_is_a_percentage() {
        let current = EngineColor::from_rgb8_const(0, 0, 0);
        let value = field_value(ColorModel::Hex, ColorField::Alpha, "40", current)
            .expect("a percentage is an alpha");
        assert!((value.a - 0.4).abs() < 0.01);
    }

    #[test]
    fn a_field_that_cannot_be_read_commits_nothing() {
        let current = EngineColor::from_rgb8_const(0, 0, 0);
        assert_eq!(
            field_value(ColorModel::Hex, ColorField::Hex, "not a colour", current),
            None,
            "a field that cannot be read commits nothing rather than a default"
        );
    }

    #[test]
    fn the_model_row_shows_the_alpha_for_every_model_but_css() {
        assert!(ColorModel::Hex.has_alpha_field());
        assert!(ColorModel::Rgb.has_alpha_field());
        assert!(ColorModel::Hsl.has_alpha_field());
        assert!(ColorModel::Hsb.has_alpha_field());
        assert!(
            !ColorModel::Css.has_alpha_field(),
            "in CSS the alpha is part of the text"
        );
    }

    // ── The state ───────────────────────────────────────────────────────────

    #[test]
    fn a_typed_hex_is_one_change_and_escape_is_none() {
        let mut state = ColorPickerState::new();
        state.open = Some(ColorTarget::Fill);
        state.draft = Some(ColorDraft {
            field: ColorField::Hex,
            text: "00FF00".to_owned(),
            select_all: true,
        });
        state.working = EngineColor::from_rgb8_const(0, 0, 0);
        state.ids = vec![NodeId(1)];
        let action = state.handle_key("enter").expect("Enter commits the colour");
        match action {
            ColorAction::Set { color, target, ids } => {
                assert_eq!(target, ColorTarget::Fill);
                assert_eq!(color.to_hex(), "00FF00");
                assert_eq!(ids, vec![NodeId(1)]);
            }
            other => panic!("Enter commits a colour, not {other:?}"),
        }

        let mut state = ColorPickerState::new();
        state.open = Some(ColorTarget::Fill);
        state.draft = Some(ColorDraft {
            field: ColorField::Hex,
            text: "00FF00".to_owned(),
            select_all: true,
        });
        assert_eq!(
            state.handle_key("escape"),
            None,
            "Escape abandons the text without touching the document"
        );
        assert!(state.draft.is_none());
    }

    #[test]
    fn a_drag_records_only_the_colour_it_ended_on() {
        let preview = EngineColor::new(0.3, 0.0, 0.0, 1.0);
        let chosen = EngineColor::new(0.1, 0.0, 0.0, 1.0);
        let previews = Rc::new(RefCell::new(ColorPickerState::new()));
        let choices = Rc::new(RefCell::new(ColorPickerState::new()));
        // The moves along the way are previews: they do not join the list.
        remember_if_finished(&previews, preview, Live::Dragging);
        remember_if_finished(&choices, chosen, Live::Finished);
        assert!(
            previews.borrow().recent.is_empty(),
            "a preview is not a choice: {:?}",
            previews.borrow().recent
        );
        assert_eq!(choices.borrow().recent, vec![chosen]);
    }

    #[test]
    fn a_recent_colour_is_remembered_once_and_by_its_eight_bit_value() {
        let mut state = ColorPickerState::new();
        let color = EngineColor::new(0.3, 0.0, 0.0, 1.0);
        state.remember(color);
        // The same colour to within an eight bit: the document stores
        // colours rounded, so the colour picked and the colour read back
        // differ by a fraction and would show as two identical swatches.
        state.remember(EngineColor::new(0.3, 0.0, 0.0, 1.0));
        assert_eq!(
            state.recent.len(),
            1,
            "a colour that rounds to the same eight bits is the same swatch"
        );
        assert_eq!(state.recent[0].to_hex(), color.to_hex());
    }

    // ── The panel, in a real window ─────────────────────────────────────────

    /// A host that records what the picker asked for.
    struct TestHost {
        model: ColorPickerModel,
        state: Rc<RefCell<ColorPickerState>>,
        commands: Vec<(String, JsonValue)>,
    }

    impl TestHost {
        fn new(model: ColorPickerModel, _cx: &mut Context<Self>) -> Self {
            Self {
                model,
                state: Rc::new(RefCell::new(ColorPickerState::new())),
                commands: Vec::new(),
            }
        }
    }

    impl ColorHost for TestHost {
        fn run_color_action(&mut self, action: ColorAction, cx: &mut Context<Self>) {
            self.commands.push(action.command());
            cx.notify();
        }

        fn begin_color_gesture(&mut self, _label: &str, _cx: &mut Context<Self>) -> bool {
            true
        }

        fn commit_color_gesture(&mut self, _cx: &mut Context<Self>) {}
    }

    impl Render for TestHost {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            panel(&self.model, self.state.clone(), cx)
        }
    }

    /// The size the picker is drawn at.
    fn window_size() -> gpui::Size<gpui::Pixels> {
        size(px(280.0), px(760.0))
    }

    /// Draw the picker into a real window and hand back the window.
    fn draw_picker(
        cx: &mut TestAppContext,
        model: ColorPickerModel,
    ) -> (Entity<TestHost>, &mut VisualTestContext) {
        let (host, window) =
            crate::engine::ui::test_window(cx, move |_, cx| TestHost::new(model, cx));
        draw(&host, window);
        (host, window)
    }

    /// Draw the picker again, after a click changed what it shows.
    fn draw(host: &Entity<TestHost>, window: &mut VisualTestContext) {
        window.draw(point(px(0.0), px(0.0)), window_size(), |_, _| {
            host.clone().into_any_element()
        });
        window.run_until_parked();
    }

    /// Click the centre of the element a selector names.
    fn click(window: &mut VisualTestContext, selector: &'static str) {
        let bounds = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the picker draws {selector}"));
        window.simulate_click(bounds.center(), Modifiers::none());
        window.run_until_parked();
    }

    #[gpui::test]
    fn the_colour_picker_lays_out_in_a_real_window(cx: &mut TestAppContext) {
        let (doc, id) = document_with_a_filled_rectangle();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        let (_host, window) = draw_picker(cx, model);

        let square = window
            .debug_bounds("color-picker-square")
            .expect("the square is laid out");
        assert!(
            square.size.width > px(0.0) && square.size.height > px(0.0),
            "the square has a real size: {:?}",
            square.size
        );
        let hue = window
            .debug_bounds("color-picker-hue")
            .expect("the hue slider is laid out");
        assert!(hue.size.width > px(0.0), "the hue slider has a real size");
        let alpha = window
            .debug_bounds("color-picker-alpha")
            .expect("the alpha slider is laid out");
        assert!(
            alpha.size.width > px(0.0),
            "the alpha slider has a real size"
        );
        assert!(
            window.debug_bounds("color-picker-field-hex").is_some(),
            "the hex field is laid out"
        );
    }

    #[gpui::test]
    fn the_colour_picker_opens_on_a_colour(cx: &mut TestAppContext) {
        let (doc, id) = document_with_a_filled_rectangle();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        let working = model.working;
        let (host, window) = draw_picker(cx, model);

        assert!(
            window.debug_bounds("color-picker-square").is_some(),
            "the picker is drawn"
        );
        // The colour the document holds is the one the picker shows.
        let state =
            window.update(|_, cx| host.read_with(cx, |host, _| host.state.borrow().clone()));
        assert_eq!(state.model, ColorModel::Hex, "Hex is the default model");
        assert_eq!(
            field_text(ColorModel::Hex, ColorField::Hex, working),
            "336699",
            "the hex field shows the colour the document holds"
        );
    }

    #[gpui::test]
    fn the_colour_picker_opens_on_a_mixed_colour(cx: &mut TestAppContext) {
        let (doc, first, second) = document_with_two_colours();
        let model = ColorPickerModel::read(&doc, &[first, second], ColorTarget::Fill, None, &[]);
        assert_eq!(model.color, Fold::Mixed);
        let (_host, window) = draw_picker(cx, model);

        assert!(
            window.debug_bounds("color-picker-square").is_some(),
            "the picker is drawn for a mixed selection too"
        );
    }

    #[gpui::test]
    fn the_scale_menu_writes_the_scale_mode_back(cx: &mut TestAppContext) {
        let (doc, id) = document_with_an_image();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        let (host, window) = draw_picker(cx, model);
        assert!(
            window.debug_bounds("color-picker-square").is_none(),
            "an image paint has no colour square: its controls take its place"
        );
        click(window, "color-picker-image-scale");
        draw(&host, window);
        click(window, "color-picker-image-scale-fit");
        let commands = window.update(|_, cx| host.read_with(cx, |host, _| host.commands.clone()));
        let (command, params) = commands.last().expect("a command");
        assert_eq!(command, "fill.set");
        assert_eq!(params["index"], serde_json::json!(0));
        assert_eq!(params["paint"]["type"], serde_json::json!("image"));
        assert_eq!(
            params["paint"]["scale_mode"],
            serde_json::json!("fit"),
            "the menu writes the mode it chose"
        );
    }

    #[gpui::test]
    fn an_image_filter_track_sets_the_adjustment(cx: &mut TestAppContext) {
        let (doc, id) = document_with_an_image();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        let (host, window) = draw_picker(cx, model);
        let track = window
            .debug_bounds("color-picker-image-filter-exposure")
            .expect("the exposure track is drawn");
        // Three quarters along the track is halfway from -1 to 1.
        let at = point(
            track.origin.x + px(f32::from(track.size.width) * 0.75),
            track.center().y,
        );
        window.simulate_click(at, Modifiers::none());
        window.run_until_parked();
        let commands = window.update(|_, cx| host.read_with(cx, |host, _| host.commands.clone()));
        let (command, params) = commands.last().expect("a command");
        assert_eq!(command, "fill.set");
        let exposure = params["paint"]["filters"]["exposure"]
            .as_f64()
            .expect("a number");
        assert!(
            (exposure - 0.5).abs() < 0.1,
            "three quarters along is 0.5, not {exposure}"
        );
    }

    #[gpui::test]
    fn the_blend_menu_writes_the_mode_back(cx: &mut TestAppContext) {
        let (doc, id) = document_with_a_filled_rectangle();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        let (host, window) = draw_picker(cx, model);
        click(window, "color-picker-blend");
        draw(&host, window);
        click(window, "color-picker-blend-multiply");
        let commands = window.update(|_, cx| host.read_with(cx, |host, _| host.commands.clone()));
        let (command, params) = commands.last().expect("a command");
        assert_eq!(command, "fill.set");
        assert_eq!(
            params["paint"]["blend"],
            serde_json::json!("multiply"),
            "the menu writes the mode it chose"
        );
    }

    #[gpui::test]
    fn a_gradient_stop_is_selected_by_a_click(cx: &mut TestAppContext) {
        let (doc, id) = document_with_a_gradient();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        let (host, window) = draw_picker(cx, model);
        let bar = window
            .debug_bounds("color-picker-gradient-bar")
            .expect("the stop bar is drawn");
        // The second stop sits at three quarters of the bar.
        let at = point(
            bar.origin.x + px(f32::from(bar.size.width) * 0.75),
            bar.center().y,
        );
        window.simulate_click(at, Modifiers::none());
        window.run_until_parked();
        let selected =
            window.update(|_, cx| host.read_with(cx, |host, _| host.state.borrow().gradient_stop));
        assert_eq!(selected, 1, "the click takes the stop under it");
    }

    #[gpui::test]
    fn a_moved_stop_reaches_the_written_paint(cx: &mut TestAppContext) {
        let (doc, id) = document_with_a_gradient();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        let (host, window) = draw_picker(cx, model);
        let bar = window
            .debug_bounds("color-picker-gradient-bar")
            .expect("the stop bar is drawn");
        let width = f32::from(bar.size.width);
        let from = point(bar.origin.x + px(width * 0.25), bar.center().y);
        let to = point(bar.origin.x + px(width * 0.5), bar.center().y);
        window.simulate_mouse_down(from, MouseButton::Left, Modifiers::none());
        window.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::none());
        window.simulate_mouse_up(to, MouseButton::Left, Modifiers::none());
        window.run_until_parked();
        let commands = window.update(|_, cx| host.read_with(cx, |host, _| host.commands.clone()));
        let (command, params) = commands.last().expect("a command");
        assert_eq!(command, "fill.set");
        let position = params["paint"]["stops"][0]["position"]
            .as_f64()
            .expect("a number");
        assert!(
            (position - 0.5).abs() < 0.05,
            "the stop moved to the pointer: {position}"
        );
    }

    #[gpui::test]
    fn the_tile_menu_writes_the_pattern_tile_back(cx: &mut TestAppContext) {
        let (doc, id) = document_with_a_pattern();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        let (host, window) = draw_picker(cx, model);
        click(window, "color-picker-pattern-tile");
        draw(&host, window);
        click(window, "color-picker-pattern-tile-horizontal-hex");
        let commands = window.update(|_, cx| host.read_with(cx, |host, _| host.commands.clone()));
        let (command, params) = commands.last().expect("a command");
        assert_eq!(command, "fill.set");
        assert_eq!(params["paint"]["type"], serde_json::json!("pattern"));
        assert_eq!(
            params["paint"]["tile"],
            serde_json::json!("horizontalHex"),
            "the menu writes the tile it chose"
        );
    }

    // ── The hue strip ──────────────────────────────────────────────────────

    /// The colour as the panel's own eight-bit spelling, `RRGGBB`.
    fn hex_of(color: Hsla) -> String {
        let rgba = color.to_rgb();
        let channel = |value: f32| format!("{:02X}", (value.clamp(0.0, 1.0) * 255.0).round() as u8);
        format!("{}{}{}", channel(rgba.r), channel(rgba.g), channel(rgba.b))
    }

    /// The hue strip is a rainbow.
    ///
    /// The bug: the strip was a gradient between the two ends of the hue, and
    /// the two ends of the hue are the same colour -- so it was a flat red
    /// bar, and the only way to pick a hue was to drag a knob along it and
    /// hope. The test samples the strip the way the screen shows it: the
    /// colours the paint actually put down.
    ///
    /// A strip that is one colour at both ends FAILS this test, which is the
    /// whole point of it.
    #[gpui::test]
    fn the_hue_bar_is_a_rainbow(cx: &mut TestAppContext) {
        let (doc, id) = document_with_a_filled_rectangle();
        let model = ColorPickerModel::read(&doc, &[id], ColorTarget::Fill, None, &[]);
        let (_host, window) = draw_picker(cx, model);
        let strip = window
            .debug_bounds("color-picker-hue")
            .expect("the hue strip is laid out");
        assert!(
            strip.size.width > px(0.0) && strip.size.height > px(0.0),
            "the strip has a real size: {:?}",
            strip.size
        );

        let painted = take_painted_hue();
        assert_eq!(
            painted.len(),
            HUE_SEGMENTS,
            "the strip is painted as twelve bands, one for every thirty degrees"
        );

        // The rainbow, sampled every sixty degrees: red, yellow, green, cyan,
        // blue, magenta, and back to red.
        for (index, expected) in [
            "FF0000", "FFFF00", "00FF00", "00FFFF", "0000FF", "FF00FF", "FF0000",
        ]
        .iter()
        .enumerate()
        {
            let at = index * (HUE_SEGMENTS / 6);
            let colour = if at == HUE_SEGMENTS {
                painted[HUE_SEGMENTS - 1].to
            } else {
                painted[at].from
            };
            assert_eq!(
                hex_of(colour),
                *expected,
                "the strip at {} degrees",
                index * 60
            );
        }

        // And no two neighbouring bands start at the same colour: a strip that
        // is one colour all the way along is a flat bar.
        for pair in painted.windows(2) {
            assert_ne!(
                hex_of(pair[0].from),
                hex_of(pair[1].from),
                "two neighbouring bands start at the same colour"
            );
        }
    }

    /// The hue the strip shows is the hue the fields show.
    ///
    /// The picker's fields read the hue out of the colour with the engine's
    /// own conversion, and the strip draws the hue with the same one, so the
    /// two cannot disagree about a colour.
    #[test]
    fn the_hue_conversion_is_exact() {
        // The standard HSV to RGB, sector by sector: 0 is red, 60 is yellow,
        // 120 is green, 180 is cyan, 240 is blue, 300 is magenta, and back to
        // red at 360.
        for (hue, expected) in [
            (0.0, "FF0000"),
            (60.0, "FFFF00"),
            (120.0, "00FF00"),
            (180.0, "00FFFF"),
            (240.0, "0000FF"),
            (300.0, "FF00FF"),
            (360.0, "FF0000"),
        ] {
            let color = Hsb {
                h: hue,
                s: 1.0,
                b: 1.0,
            }
            .to_color();
            assert_eq!(color.to_hex(), expected, "the colour at {hue} degrees");
            assert_eq!(
                hex_of(hue_color(hue)),
                expected,
                "and the strip shows the same colour at {hue} degrees"
            );
        }
    }

    /// The picker's own fields agree with the colour they describe.
    ///
    /// The hue field reads the hue out of the colour and the HSB field turns a
    /// typed hue back into a colour, so the two have to be the same hue or the
    /// field would describe a colour the document does not hold.
    #[test]
    fn the_hsb_fields_agree_with_the_colour_they_describe() {
        let color = EngineColor::from_rgb8_const(0x00, 0xFF, 0x00);
        let hsb = Hsb::from_color(color);
        assert_eq!(hsb.h, 120.0, "green is 120 degrees");
        assert_eq!(
            field_text(ColorModel::Hsb, ColorField::Hue, color),
            "120",
            "the hue field says so"
        );
        // The same hue typed back, on a colour that is already saturated: the
        // hue changes and the saturation stays.
        let typed = field_value(
            ColorModel::Hsb,
            ColorField::Hue,
            "120",
            EngineColor::from_rgb8_const(0xFF, 0x00, 0x00),
        )
        .expect("a hue is a colour");
        assert_eq!(
            typed.to_hex(),
            "00FF00",
            "and typing it back gives the colour it described"
        );
    }
}
