//! Crop bar: the crop controls under an image.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/crop_bar.rs`, which is the
//! specification: the aspect-ratio presets of crop mode (`image.cropRatio`),
//! and the action that sizes the layer to the whole image (`image.resizeToFit`).
//!
//! # The model
//!
//! [`CropModel`] is the crop in page space: the image's bounds, the crop
//! rectangle, and how the image is turned. It is pure geometry, so it is
//! testable without a window: a rectangle is clamped to the image, fitted to a
//! ratio, moved, or resized by one of the [`Handle`]s, keeping a held ratio
//! while it is dragged.
//!
//! # The state
//!
//! [`CropState`] is what the bar remembers between frames: the preset chosen
//! (and the ratio it holds while dragging), and the handle being dragged. The
//! canvas owns it through the bar, so a drag on the canvas and the buttons on
//! the bar agree on one ratio.
//!
//! # The drawing
//!
//! [`CropBar::element`] draws the bar under the image: one button per preset,
//! then the two actions. Each button has a debug selector (`crop-ratio-16-9`,
//! `crop-fit`, ...) so a window test can find it.
//!
//! # What is not here
//!
//! The egui bar's zoom slider is not ported: this slice has the ratio buttons
//! and two actions, one of which resets the zoom to 1. Leaving crop mode is the
//! canvas's, not a command, so there is no Done button here.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::NodeId;
use figcraft_engine::cmd::image::CROP_ZOOM_MAX;
use figcraft_engine::Session;
use gpui::{
    div, px, rgb, AnyElement, Bounds, Div, Hsla, InteractiveElement, IntoElement, ParentElement,
    Pixels, SharedString, Stateful, StatefulInteractiveElement, Styled,
};
use serde_json::{json, Value};

use crate::theme;

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The thinnest side a crop rectangle may take, in page units: the engine's
/// `MIN_SIDE` for a crop box.
const MIN_SIDE: f64 = 0.01;

/// A comparison slack for page-space geometry.
const EPS: f64 = 1e-9;

/// The gap between the image and the bar, and between the bar's cells.
const GAP: f32 = 6.0;

/// The bar's padding.
const PAD: f32 = 6.0;

/// The height of one cell.
const CELL_H: f32 = 22.0;

/// The corner radius of the bar and its cells.
const RADIUS: f32 = 6.0;

/// The size of a cell's label.
const FONT: f32 = 11.0;

// ---------------------------------------------------------------------------
// Aspect presets
// ---------------------------------------------------------------------------

/// One aspect preset of the bar: the `ratio` `image.cropRatio` takes (`None`:
/// Free, which holds none), and the name the button shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Aspect {
    /// The crop keeps no ratio: each side is dragged freely.
    #[default]
    Free,
    /// The image's own ratio, as it is turned.
    Original,
    /// 1:1.
    Square,
    /// 4:3.
    FourThree,
    /// 16:9.
    SixteenNine,
}

impl Aspect {
    /// Every preset, in the order the bar shows them.
    pub const ALL: [Aspect; 5] = [
        Aspect::Free,
        Aspect::Original,
        Aspect::Square,
        Aspect::FourThree,
        Aspect::SixteenNine,
    ];

    /// The name on the button.
    pub fn label(self) -> &'static str {
        match self {
            Aspect::Free => "Free",
            Aspect::Original => "Original",
            Aspect::Square => "1:1",
            Aspect::FourThree => "4:3",
            Aspect::SixteenNine => "16:9",
        }
    }

    /// The `ratio` parameter `image.cropRatio` takes, if the preset names one:
    /// Free changes nothing in the document.
    pub fn command(self) -> Option<&'static str> {
        match self {
            Aspect::Free => None,
            Aspect::Original => Some("original"),
            Aspect::Square => Some("1:1"),
            Aspect::FourThree => Some("4:3"),
            Aspect::SixteenNine => Some("16:9"),
        }
    }

    /// The width-over-height the preset holds, given the image's own ratio:
    /// `None` for Free.
    pub fn ratio(self, original: f64) -> Option<f64> {
        match self {
            Aspect::Free => None,
            Aspect::Original => Some(original),
            Aspect::Square => Some(1.0),
            Aspect::FourThree => Some(4.0 / 3.0),
            Aspect::SixteenNine => Some(16.0 / 9.0),
        }
    }

    /// The debug selector of the preset's button.
    pub fn key(self) -> &'static str {
        match self {
            Aspect::Free => "crop-ratio-free",
            Aspect::Original => "crop-ratio-original",
            Aspect::Square => "crop-ratio-1-1",
            Aspect::FourThree => "crop-ratio-4-3",
            Aspect::SixteenNine => "crop-ratio-16-9",
        }
    }
}

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// A rectangle in page space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CropRect {
    /// The left edge.
    pub x: f64,
    /// The top edge.
    pub y: f64,
    /// The width, never negative.
    pub w: f64,
    /// The height, never negative.
    pub h: f64,
}

impl CropRect {
    /// The thinnest side a crop may take.
    pub const MIN_SIDE: f64 = MIN_SIDE;

    /// A rectangle, a negative width or height turning it around.
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        let (x, w) = if w < 0.0 { (x + w, -w) } else { (x, w) };
        let (y, h) = if h < 0.0 { (y + h, -h) } else { (y, h) };
        Self { x, y, w, h }
    }

    /// The right edge.
    pub fn right(self) -> f64 {
        self.x + self.w
    }

    /// The bottom edge.
    pub fn bottom(self) -> f64 {
        self.y + self.h
    }

    /// The middle.
    pub fn center(self) -> (f64, f64) {
        (self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    /// Width over height.
    pub fn ratio(self) -> f64 {
        self.w / self.h
    }

    /// Whether it has no area.
    pub fn is_empty(self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    /// Whether `r` lies within this rectangle, up to a rounding slack.
    pub fn contains(self, r: CropRect) -> bool {
        r.x >= self.x - EPS
            && r.y >= self.y - EPS
            && r.right() <= self.right() + EPS
            && r.bottom() <= self.bottom() + EPS
    }

    /// This rectangle turned a quarter about its middle: width and height
    /// swap.
    pub fn swapped(self) -> CropRect {
        let (cx, cy) = self.center();
        CropRect::new(cx - self.h / 2.0, cy - self.w / 2.0, self.h, self.w)
    }

    /// The part of this rectangle inside `bounds`, at least [`MIN_SIDE`] on a
    /// side unless `bounds` is thinner.
    pub fn clamp(self, bounds: CropRect) -> CropRect {
        let w = self.w.min(bounds.w).max(MIN_SIDE.min(bounds.w));
        let h = self.h.min(bounds.h).max(MIN_SIDE.min(bounds.h));
        CropRect {
            x: self.x.clamp(bounds.x, bounds.right() - w),
            y: self.y.clamp(bounds.y, bounds.bottom() - h),
            w,
            h,
        }
    }

    /// The largest rectangle of `ratio` inside this one, centred.
    pub fn fit_ratio(self, ratio: f64) -> CropRect {
        if !(ratio.is_finite() && ratio > 0.0) {
            return self;
        }
        let (cx, cy) = self.center();
        let w = self.w.min(self.h * ratio);
        let h = w / ratio;
        CropRect::new(cx - w / 2.0, cy - h / 2.0, w, h)
    }

    /// Moved by `(dx, dy)`, kept inside `bounds`.
    pub fn moved(self, dx: f64, dy: f64, bounds: CropRect) -> CropRect {
        let w = self.w.min(bounds.w);
        let h = self.h.min(bounds.h);
        CropRect {
            x: (self.x + dx).clamp(bounds.x, bounds.right() - w),
            y: (self.y + dy).clamp(bounds.y, bounds.bottom() - h),
            w,
            h,
        }
    }

    /// The rectangle with `handle` dragged to `(to_x, to_y)` in page space,
    /// kept inside `bounds`, its shape following `ratio` when one is held.
    pub fn resized(
        self,
        handle: Handle,
        to_x: f64,
        to_y: f64,
        bounds: CropRect,
        ratio: Option<f64>,
    ) -> CropRect {
        if handle == Handle::Move {
            let (cx, cy) = self.center();
            return self.moved(to_x - cx, to_y - cy, bounds);
        }
        let (left, right, top, bottom) = handle.sides();
        // The edges the handle moves follow the pointer; the others stay.
        let (mut x0, mut x1) = if left {
            (to_x, self.right())
        } else if right {
            (self.x, to_x)
        } else {
            (self.x, self.right())
        };
        let (mut y0, mut y1) = if top {
            (to_y, self.bottom())
        } else if bottom {
            (self.y, to_y)
        } else {
            (self.y, self.bottom())
        };
        if x1 < x0 {
            std::mem::swap(&mut x0, &mut x1);
        }
        if y1 < y0 {
            std::mem::swap(&mut y0, &mut y1);
        }
        // Inside the image, then at least the minimum side.
        x0 = x0.max(bounds.x);
        y0 = y0.max(bounds.y);
        x1 = x1.min(bounds.right());
        y1 = y1.min(bounds.bottom());
        let min_w = MIN_SIDE.min(bounds.w);
        let min_h = MIN_SIDE.min(bounds.h);
        if x1 - x0 < min_w {
            if left {
                x0 = x1 - min_w;
            } else {
                x1 = x0 + min_w;
            }
        }
        if y1 - y0 < min_h {
            if top {
                y0 = y1 - min_h;
            } else {
                y1 = y0 + min_h;
            }
        }
        let raw = CropRect::new(x0, y0, x1 - x0, y1 - y0);
        let Some(ratio) = ratio.filter(|r| r.is_finite() && *r > 0.0) else {
            return raw.clamp(bounds);
        };
        // The shape, anchored on the side the handle does not move.
        let shaped = if (left || right) && (top || bottom) {
            let w = (x1 - x0).min((y1 - y0) * ratio);
            let h = w / ratio;
            let avail_w = if left {
                x1 - bounds.x
            } else {
                bounds.right() - x0
            };
            let avail_h = if top {
                y1 - bounds.y
            } else {
                bounds.bottom() - y0
            };
            let scale = (avail_w / w).min(avail_h / h).min(1.0);
            let (w, h) = (w * scale, h * scale);
            let x = if left { x1 - w } else { x0 };
            let y = if top { y1 - h } else { y0 };
            CropRect::new(x, y, w, h)
        } else if left || right {
            let h = y1 - y0;
            let avail = if left {
                x1 - bounds.x
            } else {
                bounds.right() - x0
            };
            let w = (h * ratio).min(avail);
            let h = w / ratio;
            let x = if left { x1 - w } else { x0 };
            CropRect::new(x, y0, w, h)
        } else {
            let w = x1 - x0;
            let avail = if top {
                y1 - bounds.y
            } else {
                bounds.bottom() - y0
            };
            let h = (w / ratio).min(avail);
            let w = h * ratio;
            let y = if top { y1 - h } else { y0 };
            CropRect::new(x0, y, w, h)
        };
        shaped.clamp(bounds)
    }
}

/// The handles of a crop rectangle: its sides, its corners, and the whole
/// rectangle to move it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// The top-left corner.
    NorthWest,
    /// The top side.
    North,
    /// The top-right corner.
    NorthEast,
    /// The right side.
    East,
    /// The bottom-right corner.
    SouthEast,
    /// The bottom side.
    South,
    /// The bottom-left corner.
    SouthWest,
    /// The left side.
    West,
    /// The whole rectangle.
    Move,
}

impl Handle {
    /// Every handle, around the rectangle and then the move one.
    pub const ALL: [Handle; 9] = [
        Handle::NorthWest,
        Handle::North,
        Handle::NorthEast,
        Handle::East,
        Handle::SouthEast,
        Handle::South,
        Handle::SouthWest,
        Handle::West,
        Handle::Move,
    ];

    /// Which edges the handle moves: left, right, top, bottom.
    fn sides(self) -> (bool, bool, bool, bool) {
        match self {
            Handle::NorthWest => (true, false, true, false),
            Handle::North => (false, false, true, false),
            Handle::NorthEast => (false, true, true, false),
            Handle::East => (false, true, false, false),
            Handle::SouthEast => (false, true, false, true),
            Handle::South => (false, false, false, true),
            Handle::SouthWest => (true, false, false, true),
            Handle::West => (true, false, false, false),
            Handle::Move => (false, false, false, false),
        }
    }

    /// A short name, for a debug selector or a cursor.
    pub fn key(self) -> &'static str {
        match self {
            Handle::NorthWest => "nw",
            Handle::North => "n",
            Handle::NorthEast => "ne",
            Handle::East => "e",
            Handle::SouthEast => "se",
            Handle::South => "s",
            Handle::SouthWest => "sw",
            Handle::West => "w",
            Handle::Move => "move",
        }
    }
}

/// How the image is turned in its layer, in quarter turns.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rotation {
    /// Not turned.
    #[default]
    Upright,
    /// A quarter turn.
    QuarterTurn,
    /// A half turn.
    HalfTurn,
    /// Three quarter turns.
    ThreeQuarterTurn,
}

impl Rotation {
    /// The turn in degrees.
    pub fn degrees(self) -> u16 {
        match self {
            Rotation::Upright => 0,
            Rotation::QuarterTurn => 90,
            Rotation::HalfTurn => 180,
            Rotation::ThreeQuarterTurn => 270,
        }
    }

    /// Whether the turn swaps the image's width and height.
    pub fn swaps_axes(self) -> bool {
        matches!(self, Rotation::QuarterTurn | Rotation::ThreeQuarterTurn)
    }

    /// The nearest quarter turn to `degrees`.
    pub fn from_degrees(degrees: f32) -> Self {
        match (degrees / 90.0).round().rem_euclid(4.0) as u8 {
            1 => Rotation::QuarterTurn,
            2 => Rotation::HalfTurn,
            3 => Rotation::ThreeQuarterTurn,
            _ => Rotation::Upright,
        }
    }
}

/// The crop in page space: the image's bounds, the crop rectangle, and how
/// the image is turned.
#[derive(Clone, Debug, PartialEq)]
pub struct CropModel {
    /// The image's rectangle on the page, in its layer's axes.
    pub image: CropRect,
    /// The crop rectangle, in page space.
    pub rect: CropRect,
    /// How the image is turned in its layer.
    pub rotation: Rotation,
}

impl CropModel {
    /// The whole image, cropped to itself.
    pub fn new(image: CropRect) -> Self {
        Self {
            image,
            rect: image,
            rotation: Rotation::Upright,
        }
    }

    /// The image's bounds: the crop never leaves them.
    pub fn bounds(&self) -> CropRect {
        self.image
    }

    /// The crop's current ratio, width over height.
    pub fn ratio(&self) -> f64 {
        self.rect.ratio()
    }

    /// The image's own ratio as it is turned: what the Original preset holds.
    pub fn original_ratio(&self) -> f64 {
        let ratio = self.image.ratio();
        if self.rotation.swaps_axes() {
            1.0 / ratio
        } else {
            ratio
        }
    }

    /// Takes `aspect`: the crop is fitted to it, and the ratio it holds is
    /// returned (Free holds none and leaves the crop as it was).
    pub fn aspect(&mut self, aspect: Aspect) -> Option<f64> {
        let ratio = aspect.ratio(self.original_ratio());
        if let Some(ratio) = ratio {
            self.rect = self.rect.fit_ratio(ratio).clamp(self.bounds());
        }
        ratio
    }

    /// Drags `handle` to `(to_x, to_y)` in page space, keeping `held` when one
    /// is given.
    pub fn drag(&mut self, handle: Handle, to: (f64, f64), held: Option<f64>) -> CropRect {
        self.rect = self.rect.resized(handle, to.0, to.1, self.bounds(), held);
        self.rect
    }

    /// Back to the whole image.
    pub fn reset(&mut self) {
        self.rect = self.image;
    }
}

// ---------------------------------------------------------------------------
// The state
// ---------------------------------------------------------------------------

/// What the bar remembers between frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CropState {
    /// The preset in effect.
    pub aspect: Aspect,
    /// The ratio a drag keeps, width over height; `None` for a free drag.
    pub held: Option<f64>,
    /// The handle being dragged, if any.
    pub drag: Option<Handle>,
}

impl CropState {
    /// Chooses `aspect`, holding the ratio it names for `original` (the
    /// image's ratio), and returns that ratio.
    pub fn choose(&mut self, aspect: Aspect, original: f64) -> Option<f64> {
        self.aspect = aspect;
        self.held = aspect.ratio(original);
        self.held
    }

    /// Starts dragging `handle`.
    pub fn begin(&mut self, handle: Handle) {
        self.drag = Some(handle);
    }

    /// Ends the drag.
    pub fn end(&mut self) {
        self.drag = None;
    }
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/// The params entering crop mode on fill `index` of layer `id`.
pub fn crop_params(id: NodeId, index: usize) -> Value {
    json!({ "ids": [id], "index": index })
}

/// The params cropping fill `index` of layer `id` to `aspect`, if the preset
/// names a ratio (Free changes nothing in the document).
pub fn ratio_params(id: NodeId, index: usize, aspect: Aspect) -> Option<Value> {
    aspect
        .command()
        .map(|ratio| json!({ "ids": [id], "index": index, "ratio": ratio }))
}

/// The params zooming fill `index` of layer `id` to `zoom`, within the
/// engine's limits.
pub fn zoom_params(id: NodeId, index: usize, zoom: f64) -> Value {
    json!({ "ids": [id], "index": index, "zoom": zoom.clamp(1.0, CROP_ZOOM_MAX) })
}

/// The params sizing layer `id` to the whole image of fill `index`.
pub fn fit_params(id: NodeId, index: usize) -> Value {
    json!({ "ids": [id], "index": index })
}

/// Run an engine command. There is no other write path.
fn run(session: &Rc<RefCell<Session>>, id: &str, params: Value) {
    let mut session = session.borrow_mut();
    if let Err(error) = session.execute(id, &params) {
        eprintln!("spool_engine_command_failed id={id} error={error}");
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// A theme colour as GPUI sees it.
fn colour(token: u32) -> Hsla {
    Hsla::from(rgb(token))
}

/// The crop bar under an image.
pub struct CropBar {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// The preset and drag the bar remembers.
    state: Rc<RefCell<CropState>>,
}

impl CropBar {
    /// The bar with a state of its own.
    pub fn new(session: Rc<RefCell<Session>>) -> Self {
        Self::with_state(session, Rc::new(RefCell::new(CropState::default())))
    }

    /// The bar with a state the canvas already owns, so a drag on the canvas
    /// and the bar agree on the ratio.
    pub fn with_state(session: Rc<RefCell<Session>>, state: Rc<RefCell<CropState>>) -> Self {
        Self { session, state }
    }

    /// The bar's state, for a canvas that owns it.
    pub fn state(&self) -> Rc<RefCell<CropState>> {
        Rc::clone(&self.state)
    }

    /// The bar under the image at `at` (the image's bounds on screen), editing
    /// fill `index` of layer `id`.
    pub fn element(
        self,
        at: Bounds<Pixels>,
        model: &CropModel,
        id: NodeId,
        index: usize,
    ) -> AnyElement {
        let chosen = self.state.borrow().aspect;
        let original = model.original_ratio();
        let mut bar = div()
            .id("crop-bar")
            .debug_selector(|| "crop-bar".to_string())
            .absolute()
            .left(at.origin.x)
            .top(at.origin.y + at.size.height + px(GAP))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(GAP))
            .p(px(PAD))
            .rounded(px(RADIUS))
            .bg(colour(theme::tokens_now().field))
            .border_1()
            .border_color(colour(theme::tokens_now().border));
        for aspect in Aspect::ALL {
            bar = bar.child(ratio_button(
                Rc::clone(&self.session),
                Rc::clone(&self.state),
                id,
                index,
                aspect,
                aspect == chosen,
                original,
            ));
        }
        bar = bar.child(divider());
        bar = bar.child(action_button(
            Rc::clone(&self.session),
            "crop-fit",
            "Resize to fit",
            "image.resizeToFit",
            fit_params(id, index),
        ));
        bar = bar.child(action_button(
            Rc::clone(&self.session),
            "crop-zoom-reset",
            "Reset zoom",
            "image.cropZoom",
            zoom_params(id, index, 1.0),
        ));
        bar.into_any_element()
    }
}

/// One cell of the bar: a label that reacts to the pointer.
fn cell(key: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(SharedString::from(key))
        .debug_selector(move || key.to_string())
        .h(px(CELL_H))
        .px(px(6.0))
        .rounded(px(RADIUS))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(FONT))
        .text_color(colour(theme::tokens_now().text_secondary))
        .hover(|style| style.bg(colour(theme::tokens_now().hover)))
        .child(label)
}

/// A ratio preset: clicking it holds its ratio and, unless it is Free, crops
/// the fill to it.
fn ratio_button(
    session: Rc<RefCell<Session>>,
    state: Rc<RefCell<CropState>>,
    id: NodeId,
    index: usize,
    aspect: Aspect,
    chosen: bool,
    original: f64,
) -> Stateful<Div> {
    let button = cell(aspect.key(), aspect.label());
    let button = if chosen {
        button
            .bg(colour(theme::tokens_now().selected_row))
            .text_color(colour(theme::tokens_now().accent))
    } else {
        button
    };
    button.on_click(move |_event, window, _cx| {
        state.borrow_mut().choose(aspect, original);
        if let Some(params) = ratio_params(id, index, aspect) {
            run(&session, "image.cropRatio", params);
        }
        window.refresh();
    })
}

/// A cell that runs one engine command when clicked.
fn action_button(
    session: Rc<RefCell<Session>>,
    key: &'static str,
    label: &'static str,
    command: &'static str,
    params: Value,
) -> Stateful<Div> {
    cell(key, label).on_click(move |_event, window, _cx| {
        run(&session, command, params.clone());
        window.refresh();
    })
}

/// A divider between the presets and the actions.
fn divider() -> AnyElement {
    div()
        .w(px(1.0))
        .h(px(16.0))
        .bg(colour(theme::tokens_now().border))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::Document;
    use gpui::{point, size, Context, Render, TestAppContext, Window};

    /// A 400 x 200 image at the origin.
    fn image() -> CropRect {
        CropRect::new(0.0, 0.0, 400.0, 200.0)
    }

    // --- the presets --------------------------------------------------------

    #[test]
    fn the_presets_name_their_ratio() {
        let original = 2.0;
        assert_eq!(Aspect::Free.ratio(original), None, "Free holds none");
        assert_eq!(Aspect::Original.ratio(original), Some(2.0));
        assert_eq!(Aspect::Square.ratio(original), Some(1.0));
        assert!((Aspect::FourThree.ratio(original).unwrap() - 4.0 / 3.0).abs() < 1e-9);
        assert_eq!(Aspect::SixteenNine.command(), Some("16:9"));
        assert_eq!(Aspect::Free.command(), None);
        assert_eq!(Aspect::ALL.len(), 5);
    }

    #[test]
    fn a_quarter_turn_swaps_the_images_ratio() {
        let mut model = CropModel::new(image());
        assert!((model.original_ratio() - 2.0).abs() < 1e-9);
        model.rotation = Rotation::QuarterTurn;
        assert!((model.original_ratio() - 0.5).abs() < 1e-9);
        assert_eq!(Rotation::from_degrees(95.0), Rotation::QuarterTurn);
        assert_eq!(Rotation::from_degrees(-90.0), Rotation::ThreeQuarterTurn);
        assert_eq!(Rotation::from_degrees(10.0), Rotation::Upright);
    }

    // --- the crop rectangle -------------------------------------------------

    #[test]
    fn a_crop_rect_is_clamped_to_the_image() {
        let image = image();
        // Hanging off the top left, and taller than the image allows.
        let r = CropRect::new(-50.0, -20.0, 300.0, 100.0).clamp(image);
        assert_eq!(r, CropRect::new(0.0, 0.0, 300.0, 100.0));
        // Larger than the image on every side: the image itself.
        assert_eq!(
            CropRect::new(-10.0, -10.0, 900.0, 900.0).clamp(image),
            image
        );
        // A sliver keeps the minimum side.
        let r = CropRect::new(10.0, 10.0, 0.0, 0.0).clamp(image);
        assert!(r.w >= CropRect::MIN_SIDE && r.h >= CropRect::MIN_SIDE);
        assert!(image.contains(r));
    }

    #[test]
    fn a_ratio_fits_inside_the_crop() {
        let r = CropRect::new(0.0, 0.0, 100.0, 100.0).fit_ratio(2.0);
        assert_eq!(r, CropRect::new(0.0, 25.0, 100.0, 50.0));
        assert!((r.ratio() - 2.0).abs() < 1e-9);
    }

    #[test]
    fn a_drag_keeps_the_rect_on_the_image_and_its_ratio() {
        let mut model = CropModel::new(image());
        model.drag(Handle::East, (1000.0, 0.0), None);
        assert_eq!(model.rect, image(), "an east drag can't leave the image");
        model.drag(Handle::SouthEast, (200.0, 300.0), Some(1.0));
        assert!(image().contains(model.rect));
        assert!((model.ratio() - 1.0).abs() < 1e-9, "{:?}", model.rect);
        // Moving keeps the size and stays inside.
        let before = model.rect;
        model.drag(Handle::Move, (-500.0, 500.0), None);
        assert_eq!(model.rect.w, before.w);
        assert_eq!(model.rect.h, before.h);
        assert!(image().contains(model.rect));
    }

    #[test]
    fn a_model_aspect_fits_the_crop() {
        let mut model = CropModel::new(image());
        assert_eq!(model.aspect(Aspect::Square), Some(1.0));
        assert!((model.ratio() - 1.0).abs() < 1e-9);
        assert!(image().contains(model.rect));
        // Free leaves the crop as it was.
        let before = model.rect;
        assert_eq!(model.aspect(Aspect::Free), None);
        assert_eq!(model.rect, before);
        model.reset();
        assert_eq!(model.rect, image());
    }

    // --- the state ----------------------------------------------------------

    #[test]
    fn choosing_a_preset_holds_its_ratio() {
        let mut state = CropState::default();
        assert_eq!(state.choose(Aspect::Original, 1.5), Some(1.5));
        assert_eq!(state.aspect, Aspect::Original);
        assert_eq!(state.choose(Aspect::Free, 1.5), None);
        state.begin(Handle::NorthWest);
        assert_eq!(state.drag, Some(Handle::NorthWest));
        state.end();
        assert_eq!(state.drag, None);
    }

    // --- the commands -------------------------------------------------------

    #[test]
    fn the_command_params_name_the_fill_and_the_preset() {
        let id = NodeId(7);
        assert_eq!(crop_params(id, 2), json!({ "ids": [7], "index": 2 }));
        assert_eq!(ratio_params(id, 0, Aspect::Free), None);
        assert_eq!(
            ratio_params(id, 1, Aspect::SixteenNine),
            Some(json!({ "ids": [7], "index": 1, "ratio": "16:9" }))
        );
        assert_eq!(fit_params(id, 3), json!({ "ids": [7], "index": 3 }));
        assert_eq!(
            zoom_params(id, 0, 9.0),
            json!({ "ids": [7], "index": 0, "zoom": CROP_ZOOM_MAX }),
            "the zoom is kept within the engine's limit"
        );
        assert_eq!(
            zoom_params(id, 0, 0.1),
            json!({ "ids": [7], "index": 0, "zoom": 1.0 })
        );
    }

    // --- the drawing --------------------------------------------------------

    /// The window the bar is drawn in.
    const WINDOW: (f32, f32) = (1200.0, 900.0);

    /// The bar on its own, under an image.
    struct BarView {
        session: Rc<RefCell<Session>>,
        state: Rc<RefCell<CropState>>,
        model: CropModel,
        at: Bounds<Pixels>,
    }

    impl Render for BarView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(WINDOW.0)).h(px(WINDOW.1)).child(
                CropBar::with_state(Rc::clone(&self.session), Rc::clone(&self.state)).element(
                    self.at,
                    &self.model,
                    NodeId(1),
                    0,
                ),
            )
        }
    }

    #[gpui::test]
    fn the_bar_is_drawn_under_the_image(cx: &mut TestAppContext) {
        let session = Rc::new(RefCell::new(Session::with_document(Document::new(
            "Project",
        ))));
        let state = Rc::new(RefCell::new(CropState::default()));
        let model = CropModel::new(image());
        let at = Bounds::new(point(px(100.0), px(80.0)), size(px(200.0), px(100.0)));
        let (view, window) = crate::engine::ui::test_window(cx, move |_, _cx| BarView {
            session,
            state,
            model,
            at,
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(WINDOW.0), px(WINDOW.1)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        let bounds = window
            .debug_bounds("crop-bar")
            .expect("the crop bar is laid out");
        assert_eq!(bounds.origin.x, px(100.0), "left with the image");
        assert!(
            bounds.origin.y >= px(180.0),
            "under the image, at 80 + 100 + a gap"
        );
        for key in [
            "crop-ratio-free",
            "crop-ratio-original",
            "crop-ratio-1-1",
            "crop-ratio-4-3",
            "crop-ratio-16-9",
            "crop-fit",
            "crop-zoom-reset",
        ] {
            assert!(window.debug_bounds(key).is_some(), "{key} is drawn");
        }
    }
}
