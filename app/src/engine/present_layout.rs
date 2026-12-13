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
//! - The overlay paint: [`PresentLayout::place_overlays`] places the overlays
//!   the presenter has open, drawing them is the presenter's.
//! - Pan gestures, flings and rubber-banding: [`PresentInput::pan`] is the
//!   offset already computed, clamped here to the pan range.

use figcraft_doc::proto::{
    Device, DeviceColor, DeviceRotation, OverlayAnchor, OverlayPosition, PrototypeSettings,
};
use figcraft_doc::{Document, NodeId};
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
// Overlays
// ---------------------------------------------------------------------------

/// An overlay to place: the state that decides where it sits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayPlacement {
    /// The overlay's layer.
    pub id: NodeId,
    /// Where on the screen it sits.
    pub position: OverlayPosition,
    /// What it anchors to: the screen, or the layer that opened it.
    pub anchor_to: OverlayAnchor,
    /// The layer that opened it, in page units.
    pub anchor: Option<Rect>,
    /// Manual position: its top-left from the anchor's (page units).
    pub offset: Option<Vec2>,
}

/// An overlay placed on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OverlayPlace {
    /// The overlay's layer.
    pub id: NodeId,
    /// How the overlay's page maps onto [`Self::rect`].
    pub place: Place,
    /// Where it draws, in window points.
    pub rect: Rect,
}

/// Where an overlay draws: if no layer on the screen opened it, the screen
/// places it, else it hangs off the layer that did.
pub fn anchored_overlay_rect(
    pos: OverlayPosition,
    anchor_to: OverlayAnchor,
    base: Rect,
    size: Vec2,
    anchor: Option<Rect>,
    offset: Option<Vec2>,
) -> Rect {
    let on_trigger = anchor.and_then(|a| {
        anchor_to.offset(
            pos,
            [a.width(), a.height()],
            [f64::from(size.x), f64::from(size.y)],
        )
    });
    match on_trigger {
        Some([x, y]) => super::present_transition::overlay_rect(
            OverlayPosition::Manual,
            base,
            size,
            anchor,
            Some(Vec2::new(x, y)),
        ),
        None => super::present_transition::overlay_rect(pos, base, size, anchor, offset),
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
    /// The overlays open over the screen, in opening order.
    pub overlays: Vec<OverlayPlace>,
    /// Overlays animating out, in the same order as the presenter's closing list.
    pub closing: Vec<OverlayPlace>,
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
            overlays: Vec::new(),
            closing: Vec::new(),
        }
    }

    /// Place `overlays` and `closing` on the screen from `doc`'s bounds: each one is
    /// its layer's bounds scaled, anchored to the screen or to the layer that opened
    /// it. An overlay the document no longer has is left out.
    pub fn place_overlays(
        &mut self,
        doc: &Document,
        overlays: &[OverlayPlacement],
        closing: &[OverlayPlacement],
    ) {
        self.overlays = overlays
            .iter()
            .filter_map(|overlay| self.place_overlay(doc, overlay))
            .collect();
        self.closing = closing
            .iter()
            .filter_map(|overlay| self.place_overlay(doc, overlay))
            .collect();
    }

    /// Where `overlay` draws, when the document still has its layer.
    pub fn place_overlay(
        &self,
        doc: &Document,
        overlay: &OverlayPlacement,
    ) -> Option<OverlayPlace> {
        let bounds = doc.world_bounds(overlay.id)?;
        let size = Vec2::new(bounds.width() * self.scale, bounds.height() * self.scale);
        let offset = overlay
            .offset
            .map(|offset| Vec2::new(offset.x * self.scale, offset.y * self.scale));
        let rect = anchored_overlay_rect(
            overlay.position,
            overlay.anchor_to,
            self.screen,
            size,
            overlay.anchor.map(|anchor| self.place.rect(anchor)),
            offset,
        );
        Some(OverlayPlace {
            id: overlay.id,
            place: Place {
                page_min: Point::new(bounds.x0, bounds.y0),
                origin: rect.origin(),
                scale: self.scale,
            },
            rect,
        })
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

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::NodeKind;
    use gpui::{Context, Render, TestAppContext};

    /// A number is the one expected, within floating point error.
    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    /// Settings for one device preset.
    fn settings(device: &str) -> PrototypeSettings {
        PrototypeSettings {
            device: device.to_owned(),
            ..PrototypeSettings::default()
        }
    }

    /// The area the full-window presenter has below its bar, in the tests.
    const AREA: Rect = Rect::new(0.0, 40.0, 1440.0, 860.0);

    /// The frame presented in the tests.
    const FRAME: Rect = Rect::new(0.0, 0.0, 894.0, 844.0);

    // --- the device presets -------------------------------------------------

    #[test]
    fn the_device_presets_are_the_engines() {
        assert_eq!(devices().len(), PrototypeSettings::DEVICES.len());
        let mut names: Vec<&str> = devices().iter().map(|d| d.name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), devices().len(), "each preset has its own name");
        assert!(
            devices().iter().all(|d| !d.colors.is_empty()),
            "every preset is drawn in a body"
        );
    }

    #[test]
    fn every_device_preset_shows_its_screen_at_its_real_resolution() {
        // figcraft's own check: the screen is the device's size, whatever the
        // window made the scale.
        for device in devices() {
            let settings = settings(device.name);
            let layout = PresentLayout::of(&PresentInput::new(FRAME, AREA, &settings));
            assert!(
                layout.chrome.is_some(),
                "{}: drawn in its body",
                device.name
            );
            let model = settings.device().expect("a preset is a device");
            assert!(
                close(layout.screen.width() / layout.scale, model.width),
                "{}: width {}",
                device.name,
                layout.screen.width() / layout.scale
            );
            assert!(
                close(layout.screen.height() / layout.scale, model.height),
                "{}: height {}",
                device.name,
                layout.screen.height() / layout.scale
            );
        }
    }

    #[test]
    fn the_bezel_follows_the_device_and_its_upright_width() {
        assert!(close(bezel("iPhone 17", 100.0).0, 6.0));
        assert!(close(bezel("iPhone 17", 100.0).1, 13.0));
        assert!(close(bezel("iPad mini", 200.0).0, 10.0));
        assert!(close(bezel("iPad mini", 200.0).1, 8.0));
        assert!(close(bezel("MacBook Air", 1000.0).0, 25.0));
        assert!(close(bezel("MacBook Air", 1000.0).1, 0.0));
        assert!(close(bezel("Desktop", 1000.0).0, 20.0));
        // A tiny screen keeps the bezel's floor.
        assert!(close(bezel("iPhone 17", 10.0).0, 6.0));
    }

    #[test]
    fn a_phone_in_landscape_is_wider_than_tall() {
        let mut settings = settings("iPhone 17");
        settings.rotation = DeviceRotation::Landscape;
        let layout = PresentLayout::of(&PresentInput::new(FRAME, AREA, &settings));
        assert!(layout.screen.width() > layout.screen.height());
        assert_eq!(layout.rotation, DeviceRotation::Landscape);
        assert_eq!(
            layout.device.expect("a device").width,
            874.0,
            "the presented device is turned"
        );
        let w = upright_w(layout.screen.size(), layout.rotation);
        let (b, _) = bezel("iPhone 17", w);
        let (_, top, bottom) = body_outset("iPhone 17", layout.screen.size(), layout.rotation);
        assert!(
            close(top, b + 3.0) && close(bottom, b + 3.0),
            "buttons above and below"
        );
    }

    // --- the scale ----------------------------------------------------------

    #[test]
    fn fit_keeps_its_padding_and_never_goes_above_100_percent() {
        let frame = Rect::new(0.0, 0.0, 1000.0, 1000.0);
        let area = Rect::new(0.0, 0.0, 1000.0, 500.0);
        let settings = PrototypeSettings::default();
        let fit = PresentLayout::of(&PresentInput::new(frame, area, &settings));
        assert!(
            close(fit.scale, 436.0 / 1000.0),
            "the 32 point padding is kept: {}",
            fit.scale
        );
        // The same frame at Fill takes the whole area.
        let view = PresentView {
            scale: PresentScale::Fill,
            device_frame: true,
        };
        let fill = PresentLayout::of(&PresentInput {
            view,
            ..PresentInput::new(frame, area, &settings)
        });
        assert!(
            close(fill.scale, 1.0),
            "fill takes the width: {}",
            fill.scale
        );
        // A small frame is never blown up by Fit.
        let small = PresentLayout::of(&PresentInput::new(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            &settings,
        ));
        assert_eq!(small.scale, 1.0);
        assert_eq!(
            small.screen,
            Rect::from_origin_size(Point::new(450.0, 350.0), Size::new(100.0, 100.0))
        );
        assert_eq!(small.clip, Rect::new(0.0, 0.0, 1000.0, 800.0));
    }

    #[test]
    fn fit_width_fills_the_width_and_actual_is_100_percent() {
        let frame = Rect::new(0.0, 0.0, 200.0, 100.0);
        let area = Rect::new(0.0, 0.0, 1000.0, 800.0);
        let settings = PrototypeSettings::default();
        let view = PresentView {
            scale: PresentScale::FitWidth,
            device_frame: true,
        };
        let wide = PresentLayout::of(&PresentInput {
            view,
            ..PresentInput::new(frame, area, &settings)
        });
        assert!(close(wide.scale, 5.0), "{}", wide.scale);
        assert!(close(wide.screen.width(), 1000.0));
        let view = PresentView {
            scale: PresentScale::Actual,
            device_frame: true,
        };
        let actual = PresentLayout::of(&PresentInput {
            view,
            ..PresentInput::new(frame, area, &settings)
        });
        assert_eq!(actual.scale, 1.0);
        assert_eq!(actual.screen.size(), Size::new(200.0, 100.0));
    }

    #[test]
    fn a_device_offers_fit_fill_and_actual_but_a_frame_also_fits_its_width() {
        let device = devices()[0];
        assert_eq!(
            PresentScale::options(Some(device)),
            [PresentScale::Fit, PresentScale::Fill, PresentScale::Actual].as_slice()
        );
        assert_eq!(PresentScale::options(None), PresentScale::ALL.as_slice());
        assert_eq!(PresentScale::Fit.next(Some(device)), PresentScale::Fill);
        assert_eq!(PresentScale::Actual.next(Some(device)), PresentScale::Fit);
        assert_eq!(PresentScale::Actual.next(None), PresentScale::Fit);
    }

    #[test]
    fn the_pane_always_fits_with_the_device_drawn() {
        let settings = settings("iPhone 17");
        let view = PresentView {
            scale: PresentScale::Fill,
            device_frame: false,
        };
        let window = PresentLayout::of(&PresentInput {
            view,
            chrome: Chrome::FULL,
            ..PresentInput::new(FRAME, AREA, &settings)
        });
        let pane = PresentLayout::of(&PresentInput {
            view,
            chrome: Chrome::PANE,
            ..PresentInput::new(FRAME, AREA, &settings)
        });
        assert!(window.chrome.is_none(), "the view turned the body off");
        assert!(pane.chrome.is_some(), "the pane draws the body");
        assert!(
            pane.scale < window.scale,
            "the pane fits instead of filling"
        );
        assert!(pane.scale <= 1.0 + 1e-9, "fit never goes above 100%");
    }

    #[test]
    fn a_responsive_frame_without_a_device_fills_at_100_percent() {
        let settings = PrototypeSettings {
            responsive: true,
            ..PrototypeSettings::default()
        };
        let frame = Rect::new(0.0, 0.0, 100.0, 50.0);
        let layout = PresentLayout::of(&PresentInput::new(
            frame,
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            &settings,
        ));
        assert_eq!(layout.scale, 1.0);
        assert_eq!(layout.screen.size(), frame.size());
    }

    // --- the place ----------------------------------------------------------

    #[test]
    fn the_frame_is_placed_in_the_screen() {
        let frame = Rect::new(10.0, 20.0, 110.0, 120.0);
        let place = Place::centered(frame, Point::new(500.0, 400.0), 2.0);
        assert_eq!(place.pt(10.0, 20.0), Point::new(400.0, 300.0));
        assert_eq!(
            place.pt(60.0, 70.0),
            Point::new(500.0, 400.0),
            "centre to centre"
        );
        assert_eq!(place.page(Point::new(400.0, 300.0)), Point::new(10.0, 20.0));
        assert_eq!(
            place.rect(Rect::new(10.0, 20.0, 60.0, 70.0)),
            Rect::new(400.0, 300.0, 500.0, 400.0)
        );
    }

    #[test]
    fn a_fitted_device_is_centred_in_the_area() {
        let settings = settings("iPhone 17");
        let layout = PresentLayout::of(&PresentInput::new(FRAME, AREA, &settings));
        // The device is what is centred; its screen is offset inside it
        // because the bezels are not symmetric (the camera side is deeper).
        let centre = layout.whole.center();
        assert!(
            close(centre.x, AREA.center().x) && close(centre.y, AREA.center().y),
            "device centre {centre:?}, area centre {:?}",
            AREA.center()
        );
    }

    // --- the overlays -------------------------------------------------------

    #[test]
    fn an_overlay_anchored_outside_its_trigger_hangs_below_it() {
        let base = Rect::new(0.0, 0.0, 100.0, 60.0);
        let size = Vec2::new(20.0, 10.0);
        let trigger = Rect::new(10.0, 20.0, 40.0, 30.0);
        // Below the trigger, centred on it: the screen does not place it.
        assert_eq!(
            anchored_overlay_rect(
                OverlayPosition::BottomCenter,
                OverlayAnchor::TriggerOutside,
                base,
                size,
                Some(trigger),
                None,
            ),
            Rect::new(15.0, 30.0, 35.0, 40.0)
        );
        // Without a trigger, the screen places it as asked.
        assert_eq!(
            anchored_overlay_rect(
                OverlayPosition::BottomCenter,
                OverlayAnchor::TriggerOutside,
                base,
                size,
                None,
                None,
            ),
            Rect::new(40.0, 50.0, 60.0, 60.0)
        );
        // Anchored to the screen: the trigger does not move it.
        assert_eq!(
            anchored_overlay_rect(
                OverlayPosition::Center,
                OverlayAnchor::Screen,
                base,
                size,
                Some(trigger),
                None,
            ),
            Rect::new(40.0, 25.0, 60.0, 35.0)
        );
    }

    /// A document with one overlay layer of `size`.
    fn overlay_doc(size: (f64, f64)) -> (Document, NodeId) {
        let mut doc = Document::new("overlays");
        let page = doc.first_page().expect("a page");
        let overlay = doc
            .create(page, NodeKind::Frame, "Overlay", 0.0, 0.0, size.0, size.1)
            .expect("an overlay");
        (doc, overlay)
    }

    /// The overlay state that centers `id` on the screen.
    fn centered(id: NodeId) -> OverlayPlacement {
        OverlayPlacement {
            id,
            position: OverlayPosition::Center,
            anchor_to: OverlayAnchor::Screen,
            anchor: None,
            offset: None,
        }
    }

    #[test]
    fn an_overlay_is_placed_on_the_screen_and_its_page_maps_onto_it() {
        let (doc, overlay) = overlay_doc((100.0, 50.0));
        let settings = PrototypeSettings::default();
        let mut layout = PresentLayout::of(&PresentInput::new(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            &settings,
        ));
        assert!(layout.overlays.is_empty(), "nothing placed yet");
        layout.place_overlays(&doc, &[centered(overlay)], &[]);
        let placed = layout.overlays[0];
        // The screen is the 100x100 frame centred at (500, 400); the overlay is
        // 100x50, centred on it.
        assert_eq!(layout.screen, Rect::new(450.0, 350.0, 550.0, 450.0));
        assert_eq!(placed.rect, Rect::new(450.0, 375.0, 550.0, 425.0));
        assert_eq!(placed.place.page_min, Point::new(0.0, 0.0));
        assert_eq!(placed.place.origin, Point::new(450.0, 375.0));
        assert_eq!(placed.place.scale, layout.scale);
    }

    #[test]
    fn an_overlays_offset_scales_with_the_view() {
        let (doc, overlay) = overlay_doc((100.0, 50.0));
        let settings = PrototypeSettings::default();
        let mut layout = PresentLayout::of(&PresentInput {
            view: PresentView {
                scale: PresentScale::Fill,
                device_frame: true,
            },
            ..PresentInput::new(
                Rect::new(0.0, 0.0, 100.0, 100.0),
                Rect::new(0.0, 0.0, 1000.0, 800.0),
                &settings,
            )
        });
        assert_eq!(layout.scale, 10.0);
        let anchor = Rect::new(0.0, 0.0, 10.0, 10.0);
        let placed = layout
            .place_overlay(
                &doc,
                &OverlayPlacement {
                    id: overlay,
                    position: OverlayPosition::Manual,
                    anchor_to: OverlayAnchor::Screen,
                    anchor: Some(anchor),
                    offset: Some(Vec2::new(10.0, 5.0)),
                },
            )
            .expect("the layer is in the document");
        // The anchor maps to (0, 0, 100, 100); the offset is page units, so it
        // scales to (100, 50) screen points.
        assert_eq!(placed.rect, Rect::new(100.0, 50.0, 1100.0, 550.0));
    }

    #[test]
    fn closing_overlays_are_placed_apart_from_the_open_ones() {
        let (doc, overlay) = overlay_doc((100.0, 50.0));
        let settings = PrototypeSettings::default();
        let mut layout = PresentLayout::of(&PresentInput::new(
            Rect::new(0.0, 0.0, 100.0, 100.0),
            Rect::new(0.0, 0.0, 1000.0, 800.0),
            &settings,
        ));
        layout.place_overlays(&doc, &[], &[centered(overlay)]);
        assert!(layout.overlays.is_empty());
        assert_eq!(layout.closing.len(), 1);
        assert_eq!(layout.closing[0].id, overlay);
        // A layer the document lost is left out of both.
        layout.place_overlays(&doc, &[centered(NodeId(999))], &[centered(NodeId(999))]);
        assert!(layout.overlays.is_empty());
        assert!(layout.closing.is_empty());
    }

    // --- the layout ---------------------------------------------------------

    #[test]
    fn what_is_bigger_than_the_window_pans_from_the_top_left() {
        let settings = settings("Desktop");
        let area = Rect::new(0.0, 0.0, 400.0, 300.0);
        let frame = Rect::new(0.0, 0.0, 1440.0, 1024.0);
        // Fit would make it fit by definition; Actual is what overflows.
        let input = PresentInput {
            view: PresentView {
                scale: PresentScale::Actual,
                ..PresentView::default()
            },
            ..PresentInput::new(frame, area, &settings)
        };
        let rest = PresentLayout::of(&input);
        assert!(rest.pan_range.x > 0.0 && rest.pan_range.y > 0.0);
        assert!(
            close(rest.pan_range.x, rest.whole.width() - area.width()),
            "the pan range is what overflows the area at Actual"
        );
        let moved = PresentLayout::of(&PresentInput {
            pan: Vec2::new(10.0, 5.0),
            ..input
        });
        assert!(close(moved.screen.x0, rest.screen.x0 - 10.0));
        assert!(close(moved.screen.y0, rest.screen.y0 - 5.0));
        // A pan past the end stops at the end.
        let end = PresentLayout::of(&PresentInput {
            pan: Vec2::new(1e6, 1e6),
            ..input
        });
        // Within a device pixel: the screen is snapped to whole pixels.
        assert!(
            (end.screen.x0 - (rest.screen.x0 - rest.pan_range.x)).abs() <= 1.0,
            "a pan past the end stops at the end: {} vs {}",
            end.screen.x0,
            rest.screen.x0 - rest.pan_range.x
        );
        assert!((end.screen.y0 - (rest.screen.y0 - rest.pan_range.y)).abs() <= 1.0);
    }

    #[test]
    fn the_screen_sits_on_whole_device_pixels() {
        let settings = settings("iPhone 17");
        let area = Rect::new(0.0, 0.0, 601.0, 401.0);
        let layout = PresentLayout::of(&PresentInput {
            ppp: 2.0,
            ..PresentInput::new(FRAME, area, &settings)
        });
        for v in [layout.screen.x0, layout.screen.y0] {
            assert_eq!((v * 2.0).round(), v * 2.0, "{v} is on a device pixel");
        }
    }

    // --- the device chrome --------------------------------------------------

    /// The chrome of one device presented in the test area.
    fn chrome(device: &str) -> DeviceChrome {
        PresentLayout::of(&PresentInput::new(FRAME, AREA, &settings(device)))
            .chrome
            .expect("the device is drawn")
    }

    #[test]
    fn a_phone_gets_its_buttons_its_slab_and_a_camera_pill() {
        let chrome = chrome("iPhone 17");
        assert_eq!(chrome.fills.len(), 5, "three buttons, the slab, the glass");
        assert_eq!(chrome.outlines.len(), 1, "the slab's edge");
        assert_eq!(chrome.glass.corners.len(), 4);
        assert!(chrome.glass.pill.is_some());
    }

    #[test]
    fn an_ipad_has_no_side_buttons_and_no_pill() {
        let chrome = chrome("iPad mini");
        assert_eq!(chrome.fills.len(), 2, "the slab and the glass");
        assert!(chrome.glass.pill.is_none());
    }

    #[test]
    fn a_macbook_has_a_lid_a_base_and_a_notch_and_no_glass() {
        let chrome = chrome("MacBook Air");
        assert_eq!(chrome.fills.len(), 4);
        assert!(chrome.outlines.is_empty());
        assert!(chrome.glass.corners.is_empty(), "a flat screen");
        assert!(chrome.glass.pill.is_none());
    }

    #[test]
    fn a_desktop_has_a_screen_a_neck_and_a_foot() {
        let chrome = chrome("Desktop");
        assert_eq!(chrome.fills.len(), 4);
        assert!(chrome.glass.corners.is_empty());
        assert!(chrome.glass.pill.is_none());
    }

    #[test]
    fn the_glass_masks_each_corner_within_its_rounding() {
        let layout = PresentLayout::of(&PresentInput::new(FRAME, AREA, &settings("iPhone 17")));
        let screen = layout.screen;
        let chrome = layout.chrome.expect("the device is drawn");
        assert_eq!(chrome.glass.corners.len(), 4);
        let r = screen.width() * 0.13;
        let corner = &chrome.glass.corners[0];
        assert_eq!(corner.points.len(), SEGMENTS + 2);
        assert_eq!(corner.points[0], Point::new(screen.x0, screen.y0));
        let centre = Point::new(screen.x0 + r, screen.y0 + r);
        for p in &corner.points {
            assert!(
                p.x <= screen.x0 + r + 1e-9 && p.y <= screen.y0 + r + 1e-9,
                "{p:?} escapes the corner"
            );
        }
        for p in &corner.points[1..] {
            let d = ((p.x - centre.x).powi(2) + (p.y - centre.y).powi(2)).sqrt();
            assert!(close(d, r), "{p:?} is off the arc");
        }
    }

    // --- the layer ----------------------------------------------------------

    /// The chrome layer in a window of its own.
    struct LayerView {
        layout: PresentLayout,
    }

    impl Render for LayerView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            // A size of its own, so the layer's bounds are the ones the test
            // says they are.
            div()
                .w(px(600.0))
                .h(px(400.0))
                .child(PresentChromeLayer::new(self.layout.clone()).element())
        }
    }

    #[gpui::test]
    fn the_chrome_layer_is_drawn_in_the_window(cx: &mut TestAppContext) {
        let layout = PresentLayout::of(&PresentInput::new(
            Rect::new(0.0, 0.0, 402.0, 874.0),
            Rect::new(0.0, 0.0, 600.0, 400.0),
            &settings("iPhone 17"),
        ));
        let (view, window) = cx.add_window_view(move |_, _| LayerView { layout });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(600.0), px(400.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        let bounds = window
            .debug_bounds("present-chrome")
            .expect("the chrome layer is laid out");
        assert_eq!(
            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            (600.0, 400.0),
            "the layer fills the window it is drawn in"
        );
    }
}
