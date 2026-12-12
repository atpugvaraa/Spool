//! Present mode layout: the player's device frame and where the screen sits.
//!
//! Ported from figcraft's `ui-egui/src/present/device.rs` and
//! `ui-egui/src/present/layout.rs`, which are the specification: the same
//! device presets, the same screen rect maths, the same scaling and centring.
//!
//! # The model
//!
//! [`PresentLayout::of`] takes the presented frame's bounds, the area the
//! player has and the page's [`PrototypeSettings`], and works out:
//!
//! - the scale the prototype is shown at ([`PresentScale`]: fit, fit width,
//!   fill, or 100%);
//! - where the device's screen is ([`PresentLayout::screen`]) and how much of
//!   the device overflows the area ([`PresentLayout::pan_range`]);
//! - how the page maps onto that screen ([`Place`]);
//! - the device body drawn around it ([`DeviceChrome`]), from the engine's own
//!   device presets ([`devices`]).
//!
//! All of it is pure maths over kurbo rectangles, so the layout is testable
//! without a window. The drawing is a separate layer over it
//! ([`PresentChromeLayer`]): the device's body behind the screen
//! ([`PresentLayout::paint_body`]), the glass over it
//! ([`PresentLayout::paint_glass`]), or both at once
//! ([`PresentLayout::paint`]).
//!
//! # What is not here
//!
//! - Presenting the prototype: interactions, hotspots, overlays, transitions,
//!   scrolling and the navigation bar.
//! - The responsive resize of the presented frame (`Presenter::respond_to`,
//!   `fit_viewport`): it mutates the document, so the presenter that owns the
//!   document does it; this module lays out the frame it is given.
//! - Overlay placement (`anchored_overlay_rect`) and the overlay places.
//! - Pan gestures, flings and rubber-banding: [`PresentInput::pan`] is the
//!   offset already computed, clamped here to the pan range.

use figcraft_doc::proto::{Device, DeviceColor, DeviceRotation, PrototypeSettings};
use figcraft_geom::{Point, Rect, Size, Vec2};
use gpui::{
    canvas, div, point, px, rgb, size, Bounds, Corners, Edges, Hsla, InteractiveElement,
    IntoElement, PaintQuad, ParentElement, PathBuilder, Pixels, Point as GPoint, Styled, Window,
};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The black glass around a device's screen.
const GLASS: Rgb = [0x16, 0x16, 0x18];

/// How many segments a rounded corner's arc is fanned into.
const SEGMENTS: usize = 12;

// ---------------------------------------------------------------------------
// The device presets
// ---------------------------------------------------------------------------

/// The device presets prototypes are presented on: the engine's own list, in
/// its order (a device is its name, its screen size in points, whether it
/// turns, and the colours it comes in).
pub fn devices() -> &'static [Device] {
    &PrototypeSettings::DEVICES
}

/// The width of a device's screen of `size` held upright (its short side when
/// turned).
pub fn upright_w(size: Size, rotation: DeviceRotation) -> f64 {
    match rotation {
        DeviceRotation::Portrait => size.width,
        DeviceRotation::Landscape => size.height,
    }
}

/// Bezel width around a device's screen of upright width `w`, and the screen's
/// corner radius.
pub fn bezel(device: &str, w: f64) -> (f64, f64) {
    match device {
        "MacBook Air" => ((w * 0.025).max(6.0), 0.0),
        "Desktop" => ((w * 0.02).max(6.0), 0.0),
        d if d.starts_with("iPad") => ((w * 0.05).max(8.0), w * 0.04),
        _ => ((w * 0.06).max(6.0), w * 0.13),
    }
}

/// How far a device's body reaches past its screen of `size`: (each side, top,
/// bottom). A phone turned to landscape has its side buttons above and below.
fn body_outset(device: &str, size: Size, rotation: DeviceRotation) -> (f64, f64, f64) {
    let w = upright_w(size, rotation);
    let (b, _) = bezel(device, w);
    match device {
        "MacBook Air" => (b + w * 0.08, b, b + (w * 0.022).max(6.0)),
        "Desktop" => (b, b, b + w * 0.08 + 6.0),
        _ if rotation == DeviceRotation::Landscape => (b, b + 3.0, b + 3.0),
        _ => (b + 3.0, b, b),
    }
}

// ---------------------------------------------------------------------------
// The scale
// ---------------------------------------------------------------------------

/// How the full-window presenter sizes the prototype.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PresentScale {
    /// Scaled down to fit the window (never above 100%).
    #[default]
    Fit,
    /// Scaled to the window's width; what's taller pans.
    FitWidth,
    /// Scaled to cover the whole window; what overflows pans.
    Fill,
    /// At 100%.
    Actual,
}

impl PresentScale {
    const ALL: [PresentScale; 4] = [
        PresentScale::Fit,
        PresentScale::FitWidth,
        PresentScale::Fill,
        PresentScale::Actual,
    ];

    /// The options the presenter offers, in the order Z cycles them: on a
    /// device there's no Fit width (the device fits, fills the window or shows
    /// at 100%).
    pub fn options(device: Option<Device>) -> &'static [PresentScale] {
        if device.is_some() {
            &[PresentScale::Fit, PresentScale::Fill, PresentScale::Actual]
        } else {
            &Self::ALL
        }
    }

    /// The option after this one (Z), wrapping round.
    pub fn next(self, device: Option<Device>) -> Self {
        let opts = Self::options(device);
        let i = opts.iter().position(|x| *x == self);
        opts.get(i.map_or(0, |i| (i + 1) % opts.len()))
            .copied()
            .unwrap_or_default()
    }
}

/// The presenter's options (the layout-relevant part of figcraft's
/// `PresentView`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentView {
    /// How the prototype is sized.
    pub scale: PresentScale,
    /// Draw the device's body around its screen.
    pub device_frame: bool,
}

impl Default for PresentView {
    fn default() -> Self {
        Self {
            scale: PresentScale::Fit,
            device_frame: true,
        }
    }
}

/// Where the player sits: the whole window or the preview pane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    Window,
    Pane,
}

/// The player's chrome around the prototype.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chrome {
    pub surface: Surface,
    /// Space kept around the device or frame (Fit only).
    pub pad: f64,
}

impl Chrome {
    /// The full-window presenter.
    pub const FULL: Chrome = Chrome {
        surface: Surface::Window,
        pad: 32.0,
    };
    /// The preview pane: it always fits, with the device drawn.
    pub const PANE: Chrome = Chrome {
        surface: Surface::Pane,
        pad: 12.0,
    };
}

// ---------------------------------------------------------------------------
// The place
// ---------------------------------------------------------------------------

/// Page → screen mapping for one presented frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The page point the mapping starts from.
    pub page_min: Point,
    /// Where `page_min` is on screen.
    pub origin: Point,
    pub scale: f64,
}

impl Place {
    /// The frame `fb` scaled by `scale` and centred on `center`.
    pub fn centered(fb: Rect, center: Point, scale: f64) -> Self {
        let size = Vec2::new(fb.width() * scale, fb.height() * scale);
        Place {
            page_min: Point::new(fb.x0, fb.y0),
            origin: center - size / 2.0,
            scale,
        }
    }

    /// A page point on screen.
    pub fn pt(&self, x: f64, y: f64) -> Point {
        self.origin
            + Vec2::new(
                (x - self.page_min.x) * self.scale,
                (y - self.page_min.y) * self.scale,
            )
    }

    /// A page rectangle on screen.
    pub fn rect(&self, r: Rect) -> Rect {
        Rect::new(
            self.pt(r.x0, r.y0).x,
            self.pt(r.x0, r.y0).y,
            self.pt(r.x1, r.y1).x,
            self.pt(r.x1, r.y1).y,
        )
    }

    /// The page point under screen point `q`.
    pub fn page(&self, q: Point) -> Point {
        Point::new(
            self.page_min.x + (q.x - self.origin.x) / self.scale,
            self.page_min.y + (q.y - self.origin.y) / self.scale,
        )
    }
}

// ---------------------------------------------------------------------------
// The layout
// ---------------------------------------------------------------------------

/// What the presenter is asked to show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentInput<'a> {
    /// The presented frame's bounds, in page units.
    pub frame: Rect,
    /// The area the player has, in window units.
    pub area: Rect,
    /// The page's prototype settings: the device, its rotation and colour, and
    /// whether it responds.
    pub settings: &'a PrototypeSettings,
    pub view: PresentView,
    pub chrome: Chrome,
    /// How far the view is panned into what overflows the area.
    pub pan: Vec2,
    /// Device pixels per point, for snapping.
    pub ppp: f64,
}

impl<'a> PresentInput<'a> {
    /// A request to show `frame` in `area` on `settings`, at the defaults:
    /// fit, the device frame drawn, the whole-window chrome, no pan, one
    /// device pixel per point.
    pub fn new(frame: Rect, area: Rect, settings: &'a PrototypeSettings) -> Self {
        Self {
            frame,
            area,
            settings,
            view: PresentView::default(),
            chrome: Chrome::FULL,
            pan: Vec2::ZERO,
            ppp: 1.0,
        }
    }
}

/// Where a presented frame sits and what it may draw into.
#[derive(Clone, Debug, PartialEq)]
pub struct PresentLayout {
    pub scale: f64,
    /// How the presented frame maps onto [`Self::screen`].
    pub place: Place,
    /// What shows the prototype: the device's screen, else the presented frame.
    pub screen: Rect,
    /// What the presented frame may draw into: the device's screen, else the
    /// whole area (shadows and overflowing content show around a frame
    /// presented without a device).
    pub clip: Rect,
    /// The presented device, when the page has one.
    pub device: Option<Device>,
    /// The device is turned to landscape.
    pub rotation: DeviceRotation,
    /// The colour of the device's body, when it is drawn around its screen.
    pub color: Option<DeviceColor>,
    /// The whole device (body included), in window units.
    pub whole: Rect,
    /// How much of the whole device overflows the area: the pan range.
    pub pan_range: Vec2,
    /// The device's body and glass, when one is drawn.
    pub chrome: Option<DeviceChrome>,
}

impl PresentLayout {
    /// Lay the presented frame out in the player's area.
    pub fn of(input: &PresentInput<'_>) -> Self {
        let settings = input.settings;
        let device = settings.device();
        let rotation = if settings.landscape() {
            DeviceRotation::Landscape
        } else {
            DeviceRotation::Portrait
        };
        // The preview pane always fits, with the device drawn.
        let view = match input.chrome.surface {
            Surface::Pane => PresentView::default(),
            Surface::Window => input.view,
        };
        let fills = settings.responsive && device.is_none();
        // Custom sizes are just a screen: no body.
        let body = device.filter(|d| view.device_frame && !d.colors.is_empty());
        let pad = if !fills && view.scale == PresentScale::Fit {
            input.chrome.pad
        } else {
            0.0
        };
        let avail = shrink(input.area, pad);
        let (sw, sh) = device.map_or((input.frame.width(), input.frame.height()), |d| {
            (d.width, d.height)
        });
        // The screen of `(sw, sh)` at `scale`, the body's outsets around it and
        // the whole size.
        let outer = |(sw, sh): (f64, f64), scale: f64| -> (Size, f64, f64, Size) {
            let size = Size::new(sw * scale, sh * scale);
            let (x, top, bottom) =
                body.map_or((0.0, 0.0, 0.0), |d| body_outset(d.name, size, rotation));
            (
                size,
                x,
                top,
                Size::new(size.width + 2.0 * x, size.height + top + bottom),
            )
        };
        // The factor that makes something of size `o` fit, fill… the available
        // space.
        let factor = |o: Size| -> f64 {
            let (kx, ky) = (
                avail.width() / o.width.max(1.0),
                avail.height() / o.height.max(1.0),
            );
            match view.scale {
                PresentScale::Fit => kx.min(ky),
                PresentScale::FitWidth => kx,
                PresentScale::Fill => kx.max(ky),
                PresentScale::Actual => 1.0,
            }
        };
        let mut scale = if fills {
            1.0
        } else {
            factor(Size::new(sw, sh))
        };
        // The body doesn't scale exactly with the screen (its edges have a
        // minimum): size it once more.
        if body.is_some() {
            scale *= factor(outer((sw, sh), scale).3);
        }
        let max = if view.scale == PresentScale::Fit {
            1.0
        } else {
            16.0
        };
        let scale = if scale.is_finite() {
            scale.clamp(0.01, max)
        } else {
            0.01
        };
        let (size, x, top, whole) = outer((sw, sh), scale);
        // What's bigger than the window pans: starting centred across and at
        // the top.
        let over = |d: f64| if d > 0.5 { d } else { 0.0 };
        let excess = Vec2::new(
            over(whole.width - avail.width()),
            over(whole.height - avail.height()),
        );
        let pan = Vec2::new(
            input.pan.x.clamp(0.0, excess.x),
            input.pan.y.clamp(0.0, excess.y),
        );
        let along = |excess: f64, min: f64, centre: f64, len: f64, pan: f64| {
            if excess > 0.0 {
                min - pan
            } else {
                centre - len / 2.0
            }
        };
        let min = Point::new(
            along(
                excess.x,
                avail.x0,
                input.area.center().x,
                whole.width,
                pan.x,
            ),
            along(
                excess.y,
                avail.y0,
                input.area.center().y,
                whole.height,
                pan.y,
            ),
        );
        // On whole device pixels, so the frame drawn there and its screen's
        // clip stay together.
        let ppp = if input.ppp.is_finite() && input.ppp > 0.0 {
            input.ppp
        } else {
            1.0
        };
        let snap = |v: f64| (v * ppp).round() / ppp;
        let screen = Rect::from_origin_size(Point::new(snap(min.x + x), snap(min.y + top)), size);
        let place = Place::centered(input.frame, screen.center(), scale);
        let clip = if device.is_some() { screen } else { input.area };
        let color = body.and_then(|_| settings.device_color());
        let chrome = body
            .zip(color)
            .map(|(d, c)| DeviceChrome::of(d.name, screen, rotation, c));
        Self {
            scale,
            place,
            screen,
            clip,
            device,
            rotation,
            color,
            whole: Rect::from_origin_size(min, whole),
            pan_range: excess,
            chrome,
        }
    }
}

// ---------------------------------------------------------------------------
// The device chrome
// ---------------------------------------------------------------------------

/// A colour, 8 bits per channel.
pub type Rgb = [u8; 3];

/// A filled rounded rectangle of a device's body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slab {
    pub rect: Rect,
    /// Corner radii clockwise from the top-left.
    pub radii: [f64; 4],
    pub color: Rgb,
}

/// A rounded-rectangle outline of a device's body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outline {
    pub rect: Rect,
    /// Corner radii clockwise from the top-left.
    pub radii: [f64; 4],
    pub width: f64,
    pub color: Rgb,
}

/// One square corner of the screen masked by glass: the corner, then the arc's
/// points, as a fan polygon.
#[derive(Clone, Debug, PartialEq)]
pub struct CornerMask {
    pub points: Vec<Point>,
}

/// The glass over a device's screen: the corner masks and the camera pill.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceGlass {
    pub corners: Vec<CornerMask>,
    pub pill: Option<Slab>,
}

/// A device's body: the slabs and outlines behind its screen, and the glass
/// over it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceChrome {
    pub fills: Vec<Slab>,
    pub outlines: Vec<Outline>,
    pub glass: DeviceGlass,
}

impl DeviceChrome {
    /// The body and glass drawn around the screen `s`.
    fn of(device: &str, s: Rect, rotation: DeviceRotation, color: DeviceColor) -> Self {
        let body = shade(color.rgb, 0.0);
        let edge = shade(color.rgb, -0.3);
        let metal = shade(color.rgb, 0.12);
        let w = upright_w(s.size(), rotation);
        let (b, screen_r) = bezel(device, w);
        let band = rim(w, b);
        let radius = |r: f64| [r.clamp(0.0, 255.0); 4];
        let mut chrome = DeviceChrome::default();
        match device {
            "MacBook Air" => {
                // The lid's coloured edge round black glass, then the base: a
                // thin slab wider than the lid, with a finger notch.
                let lid = expand(s, b);
                chrome.fills.push(Slab {
                    rect: lid,
                    radii: radius(b * 1.2),
                    color: body,
                });
                chrome.fills.push(Slab {
                    rect: shrink(lid, band),
                    radii: radius(b * 1.2 - band),
                    color: GLASS,
                });
                let base = Rect::new(
                    lid.x0 - w * 0.08,
                    lid.y1,
                    lid.x1 + w * 0.08,
                    lid.y1 + (w * 0.022).max(6.0),
                );
                chrome.fills.push(Slab {
                    rect: base,
                    radii: [2.0, 2.0, 10.0, 10.0],
                    color: metal,
                });
                let notch = Rect::from_center_size(
                    Point::new(base.center().x, base.y0 + 1.5),
                    Size::new(w * 0.12, 3.0),
                );
                chrome.fills.push(Slab {
                    rect: notch,
                    radii: radius(2.0),
                    color: edge,
                });
            }
            "Desktop" => {
                let screen = expand(s, b);
                chrome.fills.push(Slab {
                    rect: screen,
                    radii: radius(8.0),
                    color: body,
                });
                chrome.fills.push(Slab {
                    rect: shrink(screen, band),
                    radii: radius(8.0 - band),
                    color: GLASS,
                });
                let neck = Rect::new(
                    screen.center().x - w * 0.06,
                    screen.y1,
                    screen.center().x + w * 0.06,
                    screen.y1 + w * 0.08,
                );
                chrome.fills.push(Slab {
                    rect: neck,
                    radii: radius(0.0),
                    color: metal,
                });
                let foot = Rect::new(
                    neck.x0 - w * 0.06,
                    neck.y1,
                    neck.x1 + w * 0.06,
                    neck.y1 + 6.0,
                );
                chrome.fills.push(Slab {
                    rect: foot,
                    radii: radius(3.0),
                    color: edge,
                });
            }
            _ => {
                // Phones and tablets: a rounded slab (phones with side buttons).
                let slab = expand(s, b);
                if !device.starts_with("iPad") {
                    // (on the left side, from the top, length) as fractions of
                    // the upright side.
                    for (left, f0, h) in
                        [(true, 0.18, 0.06), (true, 0.27, 0.1), (false, 0.24, 0.13)]
                    {
                        let btn = match rotation {
                            DeviceRotation::Landscape => {
                                let y = if left { slab.y1 - 0.5 } else { slab.y0 - 2.5 };
                                Rect::from_origin_size(
                                    Point::new(slab.x0 + slab.width() * f0, y),
                                    Size::new(slab.width() * h, 2.5),
                                )
                            }
                            DeviceRotation::Portrait => {
                                let x = if left { slab.x0 - 2.0 } else { slab.x1 };
                                Rect::from_origin_size(
                                    Point::new(x, slab.y0 + slab.height() * f0),
                                    Size::new(2.5, slab.height() * h),
                                )
                            }
                        };
                        chrome.fills.push(Slab {
                            rect: btn,
                            radii: radius(1.0),
                            color: edge,
                        });
                    }
                }
                chrome.fills.push(Slab {
                    rect: slab,
                    radii: radius(screen_r + b),
                    color: body,
                });
                chrome.outlines.push(Outline {
                    rect: slab,
                    radii: radius(screen_r + b),
                    width: 1.0,
                    color: edge,
                });
                // The glass reaches round the screen's square corners (masked
                // by the glass over it).
                let glass = b - band;
                chrome.fills.push(Slab {
                    rect: shrink(slab, band),
                    radii: radius((screen_r + glass).min(glass * 3.4)),
                    color: GLASS,
                });
            }
        }
        chrome.glass = DeviceGlass::of(device, s, rotation);
        chrome
    }
}

impl DeviceGlass {
    /// The glass over the screen `s`: its rounded corners and, on a phone, the
    /// camera pill (at the left when turned to landscape).
    fn of(device: &str, s: Rect, rotation: DeviceRotation) -> Self {
        let w = upright_w(s.size(), rotation);
        let (_, screen_r) = bezel(device, w);
        if screen_r <= 0.0 {
            return DeviceGlass::default();
        }
        let r = screen_r.min(s.width() / 2.0).min(s.height() / 2.0);
        let mut glass = DeviceGlass {
            corners: corner_masks(s, r),
            pill: None,
        };
        if device.starts_with("iPhone") {
            let pill = match rotation {
                DeviceRotation::Landscape => Rect::from_center_size(
                    Point::new(s.x0 + w * 0.045, s.center().y),
                    Size::new(w * 0.085, w * 0.3),
                ),
                DeviceRotation::Portrait => Rect::from_center_size(
                    Point::new(s.center().x, s.y0 + w * 0.045),
                    Size::new(w * 0.3, w * 0.085),
                ),
            };
            glass.pill = Some(Slab {
                rect: pill,
                radii: [(w * 0.0425).min(255.0); 4],
                color: [0, 0, 0],
            });
        }
        glass
    }
}

/// Fill what lies between each corner of `s` and its rounding of radius `r`
/// (fans of triangles from the corner to the arc).
fn corner_masks(s: Rect, r: f64) -> Vec<CornerMask> {
    if !(r.is_finite() && r > 0.0) {
        return Vec::new();
    }
    use std::f64::consts::{FRAC_PI_2, PI};
    // (corner, centre of its arc, angle the arc starts at).
    let corners = [
        (Point::new(s.x0, s.y0), Point::new(s.x0 + r, s.y0 + r), PI),
        (
            Point::new(s.x1, s.y0),
            Point::new(s.x1 - r, s.y0 + r),
            FRAC_PI_2 * 3.0,
        ),
        (Point::new(s.x1, s.y1), Point::new(s.x1 - r, s.y1 - r), 0.0),
        (
            Point::new(s.x0, s.y1),
            Point::new(s.x0 + r, s.y1 - r),
            FRAC_PI_2,
        ),
    ];
    corners
        .into_iter()
        .map(|(corner, centre, start)| {
            let mut points = Vec::with_capacity(SEGMENTS + 2);
            points.push(corner);
            for k in 0..=SEGMENTS {
                let a = start + FRAC_PI_2 * k as f64 / SEGMENTS as f64;
                points.push(centre + Vec2::new(a.cos(), a.sin()) * r);
            }
            CornerMask { points }
        })
        .collect()
}

/// A device colour lighter (`k` > 0, towards white) or darker (`k` < 0,
/// towards black).
fn shade([r, g, b]: Rgb, k: f64) -> Rgb {
    let k = k.clamp(-1.0, 1.0);
    let f = |c: u8| {
        let c = f64::from(c);
        (if k >= 0.0 {
            c + (255.0 - c) * k
        } else {
            c * (1.0 + k)
        })
        .round()
        .clamp(0.0, 255.0) as u8
    };
    [f(r), f(g), f(b)]
}

/// The width of the coloured band round a device's glass (upright screen width
/// `w`, bezel `b`).
fn rim(w: f64, b: f64) -> f64 {
    (w * 0.016).clamp(1.5, (b * 0.5).max(1.5))
}

/// `r` grown by `by` on every side.
fn expand(r: Rect, by: f64) -> Rect {
    Rect::new(r.x0 - by, r.y0 - by, r.x1 + by, r.y1 + by)
}

/// `r` shrunk by `by` on every side, never past its middle.
fn shrink(r: Rect, by: f64) -> Rect {
    let by = by.min(r.width() * 0.5).min(r.height() * 0.5);
    expand(r, -by)
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// A model colour as GPUI sees it.
fn ink([r, g, b]: Rgb) -> Hsla {
    Hsla::from(rgb((u32::from(r) << 16)
        | (u32::from(g) << 8)
        | u32::from(b)))
}

/// Corner radii clockwise from the top-left, as GPUI corners.
fn corners(radii: [f64; 4]) -> Corners<Pixels> {
    Corners {
        top_left: px(radii[0] as f32),
        top_right: px(radii[1] as f32),
        bottom_right: px(radii[2] as f32),
        bottom_left: px(radii[3] as f32),
    }
}

/// The device frame's painter: the model's geometry in, GPUI primitives out.
struct ChromePainter<'a> {
    window: &'a mut Window,
    /// Where the layer is in the window.
    origin: GPoint<f32>,
}

impl ChromePainter<'_> {
    /// A model point in the window.
    fn at(&self, p: Point) -> GPoint<Pixels> {
        point(
            px(p.x as f32 + self.origin.x),
            px(p.y as f32 + self.origin.y),
        )
    }

    /// A model rectangle in the window.
    fn bounds(&self, r: Rect) -> Bounds<Pixels> {
        Bounds::new(
            self.at(Point::new(r.x0, r.y0)),
            size(px(r.width() as f32), px(r.height() as f32)),
        )
    }

    /// A filled rounded rectangle.
    fn fill(&mut self, slab: &Slab) {
        let bounds = self.bounds(slab.rect);
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: corners(slab.radii),
            background: ink(slab.color).into(),
            border_widths: Edges::all(px(0.0)),
            border_color: ink(slab.color).alpha(0.0),
            border_style: Default::default(),
        });
    }

    /// A rounded-rectangle outline, drawn inside its bounds.
    fn outline(&mut self, outline: &Outline) {
        let bounds = self.bounds(outline.rect);
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: corners(outline.radii),
            background: ink(outline.color).alpha(0.0).into(),
            border_widths: Edges::all(px(outline.width as f32)),
            border_color: ink(outline.color),
            border_style: Default::default(),
        });
    }

    /// One corner's glass fan: the corner and its arc as a filled polygon.
    fn mask(&mut self, mask: &CornerMask) {
        let Some((corner, arc)) = mask.points.split_first() else {
            return;
        };
        if arc.len() < 2 {
            return;
        }
        let mut path = PathBuilder::fill();
        path.move_to(self.at(*corner));
        for p in arc {
            path.line_to(self.at(*p));
        }
        path.close();
        if let Ok(path) = path.build() {
            self.window.paint_path(path, ink(GLASS));
        }
    }
}

impl DeviceChrome {
    /// The body behind the screen: every fill and outline, in paint order.
    pub fn paint_body(&self, origin: GPoint<f32>, window: &mut Window) {
        let mut painter = ChromePainter { window, origin };
        for fill in &self.fills {
            painter.fill(fill);
        }
        for outline in &self.outlines {
            painter.outline(outline);
        }
    }

    /// The glass over the screen: its rounded corners and the camera pill.
    pub fn paint_glass(&self, origin: GPoint<f32>, window: &mut Window) {
        let mut painter = ChromePainter { window, origin };
        for mask in &self.glass.corners {
            painter.mask(mask);
        }
        if let Some(pill) = &self.glass.pill {
            painter.fill(pill);
        }
    }

    /// The body and the glass together, for a frame with nothing between.
    pub fn paint(&self, origin: GPoint<f32>, window: &mut Window) {
        self.paint_body(origin, window);
        self.paint_glass(origin, window);
    }
}

impl PresentLayout {
    /// The device's body behind the screen, when one is drawn.
    pub fn paint_body(&self, origin: GPoint<f32>, window: &mut Window) {
        if let Some(chrome) = &self.chrome {
            chrome.paint_body(origin, window);
        }
    }

    /// The glass over the screen, when a device is drawn.
    pub fn paint_glass(&self, origin: GPoint<f32>, window: &mut Window) {
        if let Some(chrome) = &self.chrome {
            chrome.paint_glass(origin, window);
        }
    }

    /// The device frame on its own: the body, then the glass.
    pub fn paint(&self, origin: GPoint<f32>, window: &mut Window) {
        if let Some(chrome) = &self.chrome {
            chrome.paint(origin, window);
        }
    }
}

/// The device frame alone, as an element: the body and glass around a screen
/// the caller draws.
///
/// A plain element rather than an entity, like the canvas layers: it holds one
/// layout and draws it in its bounds, and the presenter mounts it under its
/// screen's content.
pub struct PresentChromeLayer {
    layout: PresentLayout,
}

impl PresentChromeLayer {
    /// A layer drawing `layout`'s device frame.
    pub fn new(layout: PresentLayout) -> Self {
        Self { layout }
    }

    /// The layer's element: the whole device, drawn in its bounds.
    pub fn element(self) -> impl IntoElement {
        let layout = self.layout;
        div()
            .id("present-chrome")
            .debug_selector(|| "present-chrome".to_string())
            .absolute()
            .size_full()
            .child(
                canvas(
                    move |bounds, _window, _app| bounds,
                    move |bounds, _prepainted, window, _app| {
                        let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
                        layout.paint(origin, window);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}
