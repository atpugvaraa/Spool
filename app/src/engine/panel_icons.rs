//! The Icons panel: the downloaded icon libraries' icons as tiles, searched by
//! name and shown in one variant.
//!
//! Ported from figcraft's `crates/ui-egui/src/panels/icons_panel.rs`. A click
//! places the icon in the middle of the view, at the size and in the colour set
//! above the tiles (`icons.insert`). A library that isn't downloaded yet offers
//! Download; that click is the user's own action, so it also allows downloading
//! icon libraries, which agents can't turn on.
//!
//! Find by drawing opens an area to sketch an icon's shape in with the pointer;
//! while it holds a drawing, the tiles are the icons most like it first
//! (`icons::sketch`, as `icons.sketch`), still narrowed by the search words.

use figcraft_engine::icons::sketch::SketchError;
use figcraft_engine::icons::{self, Library};

/// The padding around the panel's contents (points).
const PAD: f32 = 16.0;
/// The smallest tile (points); tiles grow to fill a row.
const TILE: f32 = 40.0;
/// The gap between tiles (points).
const GAP: f32 = 4.0;
/// The icon drawn in a tile (points).
const GLYPH: f32 = 24.0;
/// Thumbnails rendered per frame.
const THUMBS_PER_FRAME: usize = 24;
/// Thumbnails kept; past this the cache starts again.
const MAX_THUMBS: usize = 2000;
/// The drawing area's height (points).
const SKETCH_H: f32 = 140.0;

/// What the controls above the tiles are set to.
#[derive(Clone)]
pub struct Choice {
    /// The library's id.
    pub library: &'static str,
    /// The variant shown.
    pub variant: String,
    /// The search words.
    pub query: String,
    /// The size an icon is placed at.
    pub size: f64,
    /// The colour an icon is placed in.
    pub color: figcraft_doc::color::Color,
    /// The colour field's text (kept while it doesn't name a colour).
    pub color_text: String,
    /// Find by drawing is open.
    pub sketching: bool,
    /// The drawing: strokes of points in the drawing area (points from its
    /// top-left).
    pub strokes: Vec<Vec<(f64, f64)>>,
    /// A stroke is being drawn.
    pub drawing: bool,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            library: "",
            variant: String::new(),
            query: String::new(),
            size: 24.0,
            color: figcraft_doc::color::Color::BLACK,
            color_text: figcraft_doc::color::Color::BLACK.to_hex(),
            sketching: false,
            strokes: Vec::new(),
            drawing: false,
        }
    }
}

/// What a ranking depends on: library, variant, search words and the drawing's
/// points themselves (a new drawing with as many points per stroke is still
/// another drawing).
pub type SketchKey = (&'static str, String, String, Vec<Vec<(f64, f64)>>);

/// The key a drawing is ranked under.
pub fn sketch_key(lib: &'static str, c: &Choice) -> SketchKey {
    (lib, c.variant.clone(), c.query.clone(), c.strokes.clone())
}

/// Add `p` to the drawing, as a new stroke or to the last one, while it has
/// fewer than [`icons::sketch::MAX_POINTS`] points; false (nothing added) once
/// it's full.
pub fn add_point(strokes: &mut Vec<Vec<(f64, f64)>>, p: (f64, f64), new_stroke: bool) -> bool {
    if strokes.iter().map(Vec::len).sum::<usize>() >= icons::sketch::MAX_POINTS {
        return false;
    }
    match strokes.last_mut() {
        Some(last) if !new_stroke => last.push(p),
        _ => strokes.push(vec![p]),
    }
    true
}

/// Carry the stroke being drawn on to `p`, unless `p` is too near its last
/// point to add anything (under a point and a half); false once the drawing is
/// full.
pub fn extend_stroke(strokes: &mut Vec<Vec<(f64, f64)>>, p: (f64, f64)) -> bool {
    if strokes
        .last()
        .and_then(|s| s.last())
        .is_some_and(|q| (p.0 - q.0).hypot(p.1 - q.1) < 1.5)
    {
        return true;
    }
    add_point(strokes, p, false)
}

/// What's wrong with the drawing, in the user's words.
pub fn sketch_problem(e: SketchError) -> &'static str {
    match e {
        SketchError::Empty => "Draw an icon's shape to find icons like it.",
        SketchError::Dot => "That's a single dot. Draw the icon's shape to find icons like it.",
        SketchError::TooManyPoints(_) => {
            "The drawing has too many points. Clear it and draw again."
        }
        SketchError::NotANumber => "The drawing can't be read. Clear it and draw again.",
    }
}

/// The name the panel shows for a variant.
pub fn variant_label(v: &str) -> &'static str {
    match v {
        "thin" => "Thin",
        "light" => "Light",
        "bold" => "Bold",
        "fill" => "Fill",
        "duotone" => "Duotone",
        _ => "Regular",
    }
}

/// A library's name, as the panel shows it.
pub fn library_label(lib: &Library) -> &'static str {
    lib.name
}
