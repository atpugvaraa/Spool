//! The stamp and emote wheel: hold Y over a board for the stamps on the
//! outer ring and the emotes on the inner one; over a design file in a live
//! session, for the emotes alone.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/stamp_wheel.rs`. A stamp
//! goes on through `board.stamp`, as from the Stamp tool; an emote plays
//! through `board.emote` on a board and `collab.emote` in a design file.
//!
//! # What this file owns
//!
//! - the model: [`Rings`] (a board's two rings or a design file's one),
//!   [`Slot`], the hit tests [`slot_at`] and [`click_at`], and [`Wheel`] /
//!   [`WheelState`] with the highlight, the tap-versus-hold release and the
//!   document/page identity that closes the wheel when either changes;
//! - the drawing: [`StampWheelLayer`], the disc, its rings, the highlighted
//!   sector, the stamp badges and emote art, and the label pill;
//! - the emote bursts the wheel and the live session start.
//!
//! The keys are read by the canvas, which calls [`key_down`] and [`key_up`]
//! before its own handling; the layer takes the pointer while the wheel is
//! open.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use figcraft_doc::{NodeId, Stamp};
use figcraft_engine::board::{is_board, Emote, EMOTE_SECS};
use figcraft_engine::{Session, ViewState};
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, PaintQuad,
    ParentElement, PathBuilder, Pixels, Point as GPoint, SharedString, Styled, TextRun, Window,
};
use serde_json::{json, Value};

use super::{page_to_screen, screen_to_page, Viewport};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The held key that opens the wheel.
pub const KEY: &str = "y";

/// The empty middle (a release there cancels), the emote ring's outer edge
/// and the stamp ring's.
const HOLE: f32 = 28.0;
const INNER: f32 = 74.0;
const OUTER: f32 = 126.0;

/// A release this soon after the press (with nothing picked) leaves the wheel
/// open, for a click or the keys (seconds).
const TAP: f64 = 0.3;

/// The wheel's colours: the disc, its border, the highlighted sector, and the
/// ink of the stamps' marks and the labels.
const MENU_HEX: u32 = 0x2C2C2E;
const BORDER_HEX: u32 = 0x5A5A5E;
const HOVER_HEX: u32 = 0x49494E;
const TEXT_HEX: u32 = 0xF2F2F4;

/// How far past the canvas a burst's point may be and still show some of it
/// (its copies rise, drift and grow; its sender's name hangs under it).
const BURST_REACH: f32 = 160.0;

/// The copies of an emote in a burst, each (sideways drift in points, delay in
/// seconds).
const COPIES: [(f32, f64); 5] = [
    (0.0, 0.0),
    (-22.0, 0.12),
    (20.0, 0.22),
    (-9.0, 0.34),
    (11.0, 0.45),
];

fn hsla(hex: u32) -> Hsla {
    Hsla::from(rgb(hex))
}

fn menu() -> Hsla {
    hsla(MENU_HEX)
}

fn border() -> Hsla {
    hsla(BORDER_HEX)
}

fn hover() -> Hsla {
    hsla(HOVER_HEX)
}

fn ink() -> Hsla {
    hsla(TEXT_HEX)
}

fn clear() -> Hsla {
    ink().alpha(0.0)
}

// ---------------------------------------------------------------------------
// The model
// ---------------------------------------------------------------------------

/// The rings a wheel shows: a board's stamps and emotes, or a design file's
/// emotes alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rings {
    /// A board: the stamps outside, the emotes inside.
    Board,
    /// A design file: the emotes alone.
    Design,
}

impl Rings {
    /// The rings of the file at hand.
    pub fn of(board: bool) -> Self {
        if board {
            Rings::Board
        } else {
            Rings::Design
        }
    }

    /// Whether this is a board's wheel.
    pub fn is_board(self) -> bool {
        matches!(self, Rings::Board)
    }

    /// How many stamps the wheel has: a board's all of them, a design file's
    /// none.
    fn stamps(self) -> usize {
        match self {
            Rings::Board => Stamp::ALL.len(),
            Rings::Design => 0,
        }
    }

    /// How many segments the wheel has.
    pub fn count(self) -> usize {
        self.stamps() + Emote::ALL.len()
    }

    /// The wheel's outer edge: the stamp ring's on a board, else the emote
    /// ring's.
    fn edge(self) -> f32 {
        match self {
            Rings::Board => OUTER,
            Rings::Design => INNER,
        }
    }
}

/// What a segment of the wheel holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Stamp(Stamp),
    Emote(Emote),
}

impl Slot {
    /// Its name for screen readers and under the wheel.
    pub fn name(self) -> &'static str {
        match self {
            Slot::Stamp(Stamp::ThumbsUp) => "Thumbs up stamp",
            Slot::Stamp(Stamp::Heart) => "Heart stamp",
            Slot::Stamp(Stamp::PlusOne) => "Plus one stamp",
            Slot::Stamp(Stamp::Star) => "Star stamp",
            Slot::Stamp(Stamp::Question) => "Question stamp",
            Slot::Stamp(Stamp::Check) => "Check stamp",
            Slot::Emote(Emote::Heart) => "Heart emote",
            Slot::Emote(Emote::ThumbsUp) => "Thumbs up emote",
            Slot::Emote(Emote::Laugh) => "Laugh emote",
            Slot::Emote(Emote::Fire) => "Fire emote",
            Slot::Emote(Emote::Clap) => "Clap emote",
        }
    }
}

/// Segment `i`'s ring (radii) and its place on it: (inner radius, outer
/// radius, index, count).
fn ring_of(i: usize, rings: Rings) -> (f32, f32, usize, usize) {
    let stamps = rings.stamps();
    if i < stamps {
        (INNER, OUTER, i, stamps)
    } else {
        (HOLE, INNER, i - stamps, Emote::ALL.len())
    }
}

/// The segments in keyboard order: on a board the stamps (outer ring), then
/// the emotes (inner ring); elsewhere the emotes alone.
pub fn slots(rings: Rings) -> impl Iterator<Item = Slot> {
    let stamps: &[Stamp] = if rings.is_board() { &Stamp::ALL } else { &[] };
    stamps
        .iter()
        .copied()
        .map(Slot::Stamp)
        .chain(Emote::ALL.into_iter().map(Slot::Emote))
}

/// The middle of segment `i`'s arc, as an angle (radians, clockwise from
/// straight up on screen).
pub fn angle_of(i: usize, rings: Rings) -> f32 {
    let (_, _, k, n) = ring_of(i, rings);
    k as f32 * std::f32::consts::TAU / n as f32
}

/// The segment at `offset` from the middle of the wheel: by the ring its
/// distance falls in (past the outer edge still the outer ring's), then its
/// angle. None in the middle.
pub fn slot_at(offset: GPoint<f32>, rings: Rings) -> Option<usize> {
    let r = (offset.x * offset.x + offset.y * offset.y).sqrt();
    if r < HOLE {
        return None;
    }
    let (first, n) = if r < INNER || !rings.is_board() {
        (rings.stamps(), Emote::ALL.len())
    } else {
        (0, Stamp::ALL.len())
    };
    let a = offset.x.atan2(-offset.y).rem_euclid(std::f32::consts::TAU);
    let step = std::f32::consts::TAU / n as f32;
    Some(first + ((a / step).round() as usize) % n)
}

/// The segment a click at `offset` from the wheel's middle lands on: None in
/// the middle or outside the wheel.
pub fn click_at(offset: GPoint<f32>, rings: Rings) -> Option<usize> {
    if (offset.x * offset.x + offset.y * offset.y).sqrt() > rings.edge() {
        return None;
    }
    slot_at(offset, rings)
}

/// The open wheel.
#[derive(Clone, Copy, Debug)]
pub struct Wheel {
    /// Its middle on screen, and the page point it places at.
    pub at: GPoint<f32>,
    page: (f64, f64),
    /// The document and page it was opened on: it closes when either changes.
    of: (u64, NodeId),
    /// The highlighted segment.
    pub hi: Option<usize>,
    opened: Instant,
    /// The key is still down since it opened it.
    held: bool,
    pointer: Option<GPoint<f32>>,
    /// The keys moved the highlight: its segment takes the keyboard.
    keyed: bool,
    /// A board's wheel, with the stamps; a design file's has the emotes alone.
    pub rings: Rings,
}

/// What an update to the wheel asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// The wheel stays open.
    Stay,
    /// The wheel closes, placing segment `Some(i)` or nothing.
    Pick(Option<usize>),
}

impl Wheel {
    fn offset(&self, at: GPoint<f32>) -> GPoint<f32> {
        point(at.x - self.at.x, at.y - self.at.y)
    }
}

/// The wheel's state between frames: the open wheel, and where the canvas is.
#[derive(Clone, Debug)]
pub struct WheelState {
    /// The open wheel.
    pub wheel: Option<Wheel>,
    /// Where the canvas is: the layer's own bounds.
    pub viewport: Viewport,
}

impl Default for WheelState {
    fn default() -> Self {
        Self {
            wheel: None,
            viewport: Viewport::empty(),
        }
    }
}

impl WheelState {
    /// Whether the wheel is open.
    pub fn is_open(&self) -> bool {
        self.wheel.is_some()
    }

    /// Open the wheel at `at` on screen (the point it places at), over the
    /// page the session shows.
    pub fn open(&mut self, session: &Session, at: GPoint<f32>, held: bool, now: Instant) -> bool {
        let Ok(ds) = session.ds() else {
            return false;
        };
        let p = screen_to_page(&ds.view, self.viewport, at);
        self.wheel = Some(Wheel {
            at,
            page: (p.x, p.y),
            of: (ds.uid, ds.page),
            hi: None,
            opened: now,
            held,
            pointer: None,
            keyed: false,
            rings: Rings::of(is_board(&ds.doc)),
        });
        true
    }

    /// Close it.
    pub fn close(&mut self) {
        self.wheel = None;
    }

    /// Whether the wheel was opened on a document or page the session has
    /// left: it belongs to the page it opened on.
    pub fn stale(&self, session: &Session) -> bool {
        let Some(w) = self.wheel else {
            return false;
        };
        session.ds().map(|d| (d.uid, d.page)).ok() != Some(w.of)
    }

    /// The pointer moved to `at`: the segment under it is highlighted. The
    /// first move only records the pointer, so opening under it highlights
    /// nothing until it moves.
    pub fn pointer_moved(&mut self, at: GPoint<f32>) -> bool {
        let Some(w) = &mut self.wheel else {
            return false;
        };
        if w.pointer == Some(at) {
            return true;
        }
        if w.pointer.is_some() {
            w.hi = slot_at(w.offset(at), w.rings);
            w.keyed = false;
        }
        w.pointer = Some(at);
        true
    }

    /// A key went down while the wheel is open: the arrows move the
    /// highlight, Enter picks it, Escape cancels. None for a key the wheel
    /// leaves alone.
    pub fn key_down(&mut self, key: &str) -> Option<Step> {
        let w = self.wheel.as_mut()?;
        let step: i32 = match key {
            "arrowright" | "arrowdown" => 1,
            "arrowleft" | "arrowup" => -1,
            "escape" => return Some(Step::Pick(None)),
            "enter" => return Some(Step::Pick(w.hi)),
            _ => return None,
        };
        let from = w.hi.map_or(if step > 0 { -1 } else { 0 }, |h| h as i32);
        w.hi = Some((from + step).rem_euclid(w.rings.count() as i32) as usize);
        w.keyed = true;
        Some(Step::Stay)
    }

    /// Whether the keys moved the highlight: its segment takes the keyboard.
    pub fn keyed(&self) -> bool {
        self.wheel.is_some_and(|w| w.keyed)
    }

    /// The wheel's key came up: a quick tap with nothing picked leaves it
    /// open for a click or the keys; a hold let go picks what it is on.
    /// None when the key was not the wheel's.
    pub fn release(&mut self, now: Instant) -> Option<Step> {
        let w = self.wheel.as_mut()?;
        if !w.held {
            return None;
        }
        w.held = false;
        let held = now.saturating_duration_since(w.opened) > Duration::from_secs_f64(TAP);
        if w.hi.is_some() || held {
            Some(Step::Pick(w.hi))
        } else {
            Some(Step::Stay)
        }
    }

    /// A click at `at`: the segment under it, or nothing in the middle or
    /// outside the wheel.
    pub fn click(&mut self, at: GPoint<f32>) -> Option<Step> {
        let w = self.wheel.as_ref()?;
        Some(Step::Pick(click_at(w.offset(at), w.rings)))
    }
}

