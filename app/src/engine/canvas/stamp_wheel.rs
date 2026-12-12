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

// ---------------------------------------------------------------------------
// The commands
// ---------------------------------------------------------------------------

/// Whether the wheel may open: not while typing, not in the middle of a
/// gesture on the canvas, and in a design file only when the live session
/// takes emotes.
pub fn can_open(session: &Session) -> bool {
    let Ok(ds) = session.ds() else {
        return false;
    };
    if ds.text_edit.is_some() || ds.vector_edit.is_some() || ds.interaction.is_some() {
        return false;
    }
    is_board(&ds.doc) || session.emote_blocker().is_none()
}

/// Segment `i`'s stamp at `page`, stuck to the object there (as the Stamp
/// tool places it), or its emote there: a board's wheel or a design file's,
/// whose emotes go to its live session.
pub fn place(session: &mut Session, i: usize, (x, y): (f64, f64), rings: Rings) -> Option<Value> {
    let (id, params) = match slots(rings).nth(i)? {
        Slot::Stamp(s) => ("board.stamp", json!({"x": x, "y": y, "stamp": s.id()})),
        Slot::Emote(e) if rings.is_board() => {
            ("board.emote", json!({"kind": e.id(), "x": x, "y": y}))
        }
        Slot::Emote(e) => ("collab.emote", json!({"kind": e.id(), "x": x, "y": y})),
    };
    match session.execute(id, &params) {
        Ok(value) => Some(value),
        Err(error) => {
            eprintln!("spool_engine_command_failed id={id} error={error}");
            None
        }
    }
}

/// Apply a step: a pick closes the wheel and places its segment.
fn apply(state: &Rc<RefCell<WheelState>>, session: &Rc<RefCell<Session>>, step: Step) -> bool {
    let Step::Pick(choice) = step else {
        return true;
    };
    let wheel = state.borrow().wheel;
    state.borrow_mut().close();
    if let (Some(w), Some(i)) = (wheel, choice) {
        place(&mut session.borrow_mut(), i, w.page, w.rings);
    }
    true
}

/// A key went down on the canvas: open the wheel on its key, or give an open
/// wheel its keys. Whether the key was the wheel's.
pub fn key_down(
    state: &Rc<RefCell<WheelState>>,
    session: &Rc<RefCell<Session>>,
    event: &KeyDownEvent,
    window: &mut Window,
) -> bool {
    let key = event.keystroke.key.as_str();
    if state.borrow().is_open() {
        let stale = state.borrow().stale(&session.borrow());
        if stale {
            state.borrow_mut().close();
            window.refresh();
            return true;
        }
        let Some(step) = state.borrow_mut().key_down(key) else {
            return false;
        };
        window.refresh();
        return apply(state, session, step);
    }
    let m = &event.keystroke.modifiers;
    if key != KEY || event.is_held || m.control || m.alt || m.shift || m.platform {
        return false;
    }
    if !can_open(&session.borrow()) {
        return false;
    }
    let at = window.mouse_position();
    // The wheel opens under the pointer, on the canvas: not from a panel.
    if !state.borrow().viewport.bounds().contains(&at) {
        return false;
    }
    let at = point(f32::from(at.x), f32::from(at.y));
    let opened = {
        let session = session.borrow();
        state.borrow_mut().open(&session, at, true, Instant::now())
    };
    if opened {
        window.refresh();
    }
    opened
}

/// The wheel's key came up: whether it was the wheel's.
pub fn key_up(
    state: &Rc<RefCell<WheelState>>,
    session: &Rc<RefCell<Session>>,
    event: &KeyUpEvent,
    window: &mut Window,
) -> bool {
    if event.keystroke.key != KEY {
        return false;
    }
    let Some(step) = state.borrow_mut().release(Instant::now()) else {
        return false;
    };
    window.refresh();
    apply(state, session, step)
}

// ---------------------------------------------------------------------------
// Emote bursts
// ---------------------------------------------------------------------------

/// Where a burst at page point (`x`, `y`) shows on screen, when any of it
/// shows within `clip`: a point that lands far off the canvas, or past what
/// screen coordinates hold, has none.
pub fn burst_at(
    view: &ViewState,
    viewport: Viewport,
    clip: Bounds<Pixels>,
    x: f64,
    y: f64,
) -> Option<GPoint<f32>> {
    let at = page_to_screen(view, viewport, x, y);
    let within = |v: f32, lo: Pixels, hi: Pixels| {
        v >= f32::from(lo) - BURST_REACH && v <= f32::from(hi) + BURST_REACH
    };
    (at.x.is_finite()
        && at.y.is_finite()
        && within(at.x, clip.left(), clip.right())
        && within(at.y, clip.top(), clip.bottom()))
    .then_some(at)
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// An annular sector around `c` from radius `r0` to `r1`, `span` wide about
/// angle `a`, as a polygon.
fn sector(c: GPoint<f32>, r0: f32, r1: f32, a: f32, span: f32) -> Vec<GPoint<Pixels>> {
    const STEPS: usize = 12;
    let at = |r: f32, k: usize| {
        let b = a - span / 2.0 + span * k as f32 / STEPS as f32;
        point(px(c.x + r * b.sin()), px(c.y - r * b.cos()))
    };
    (0..=STEPS)
        .map(|k| at(r1, k))
        .chain((0..=STEPS).rev().map(|k| at(r0, k)))
        .collect()
}

/// A circle as two half arcs.
fn circle(b: &mut PathBuilder, c: GPoint<Pixels>, r: Pixels) {
    b.move_to(point(c.x + r, c.y));
    b.arc_to(point(r, r), px(0.0), false, true, point(c.x - r, c.y));
    b.arc_to(point(r, r), px(0.0), false, true, point(c.x + r, c.y));
    b.close();
}

/// A token of SVG path data.
enum Tok {
    Cmd(char),
    Num(f32),
}

/// Split path data into commands and numbers.
fn tokens(d: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut num = String::new();
    let flush = |num: &mut String, out: &mut Vec<Tok>| {
        if !num.is_empty() {
            if let Ok(n) = num.parse::<f32>() {
                out.push(Tok::Num(n));
            }
            num.clear();
        }
    };
    for ch in d.chars() {
        if ch.is_ascii_alphabetic() {
            flush(&mut num, &mut out);
            out.push(Tok::Cmd(ch));
        } else if ch == '-' || ch == '+' {
            flush(&mut num, &mut out);
            num.push(ch);
        } else if ch.is_ascii_digit() || ch == '.' {
            num.push(ch);
        } else {
            flush(&mut num, &mut out);
        }
    }
    flush(&mut num, &mut out);
    out
}

/// Add SVG path data to `b`, mapping the 40-unit box onto `cell`. The data
/// uses M, L, H, V, C, Q and Z (absolute); a Q becomes a cubic, since GPUI
/// has no quad.
fn add_svg(b: &mut PathBuilder, d: &str, cell: Bounds<Pixels>) {
    let (ox, oy) = (f32::from(cell.origin.x), f32::from(cell.origin.y));
    let (w, h) = (f32::from(cell.size.width), f32::from(cell.size.height));
    let map = |x: f32, y: f32| point(px(ox + x / 40.0 * w), px(oy + y / 40.0 * h));
    let toks = tokens(d);
    let mut i = 0;
    let mut cmd = 'M';
    let mut cur = (0.0_f32, 0.0_f32);
    let mut start = cur;
    while i < toks.len() {
        if let Tok::Cmd(c) = toks[i] {
            cmd = c;
            i += 1;
            if c == 'Z' {
                b.close();
                cur = start;
                continue;
            }
        }
        let need = match cmd {
            'M' | 'L' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'Q' => 4,
            _ => 0,
        };
        if need == 0 || i + need > toks.len() {
            break;
        }
        let mut v = [0.0_f32; 6];
        let mut got = 0;
        for tok in &toks[i..i + need] {
            match tok {
                Tok::Num(n) => {
                    v[got] = *n;
                    got += 1;
                }
                Tok::Cmd(_) => break,
            }
        }
        if got != need {
            break;
        }
        i += need;
        match cmd {
            'M' => {
                cur = (v[0], v[1]);
                start = cur;
                b.move_to(map(cur.0, cur.1));
                cmd = 'L';
            }
            'L' => {
                cur = (v[0], v[1]);
                b.line_to(map(cur.0, cur.1));
            }
            'H' => {
                cur.0 = v[0];
                b.line_to(map(cur.0, cur.1));
            }
            'V' => {
                cur.1 = v[0];
                b.line_to(map(cur.0, cur.1));
            }
            'C' => {
                let (p1, p2, p3) = ((v[0], v[1]), (v[2], v[3]), (v[4], v[5]));
                b.cubic_bezier_to(map(p1.0, p1.1), map(p2.0, p2.1), map(p3.0, p3.1));
                cur = p3;
            }
            'Q' => {
                let q = (v[0], v[1]);
                let p = (v[2], v[3]);
                let c1 = (
                    cur.0 + 2.0 / 3.0 * (q.0 - cur.0),
                    cur.1 + 2.0 / 3.0 * (q.1 - cur.1),
                );
                let c2 = (p.0 + 2.0 / 3.0 * (q.0 - p.0), p.1 + 2.0 / 3.0 * (q.1 - p.1));
                b.cubic_bezier_to(map(c1.0, c1.1), map(c2.0, c2.1), map(p.0, p.1));
                cur = p;
            }
            _ => {}
        }
    }
}

/// Paint SVG path data in `colour`, filled or stroked.
fn paint_svg(
    window: &mut Window,
    d: &str,
    cell: Bounds<Pixels>,
    filled: bool,
    weight: f32,
    colour: Hsla,
) {
    let mut b = if filled {
        PathBuilder::fill()
    } else {
        PathBuilder::stroke(px(weight))
    };
    add_svg(&mut b, d, cell);
    if let Ok(path) = b.build() {
        window.paint_path(path, colour);
    }
}

/// The stamp badge's colour (the mark is white on it).
fn stamp_colour(stamp: Stamp) -> Hsla {
    hsla(match stamp {
        Stamp::ThumbsUp => 0x3B82E8,
        Stamp::Heart => 0xE5485F,
        Stamp::PlusOne => 0x2EA063,
        Stamp::Star => 0xEE9B1A,
        Stamp::Question => 0x845ED8,
        Stamp::Check => 0x14968C,
    })
}

/// An emote's picture on a 40-unit box: its parts as (SVG path data,
/// filled), their colour, and a disc behind them (the laughing face's).
fn emote_art(e: Emote) -> (&'static [(&'static str, bool)], u32, Option<u32>) {
    const RED: u32 = 0xE5485F;
    const BLUE: u32 = 0x3B82E8;
    const INK: u32 = 0x4A3212;
    const GOLD: u32 = 0xF6C32E;
    const ORANGE: u32 = 0xF26B1D;
    const AMBER: u32 = 0xE89A1C;
    match e {
        Emote::Heart => (
            &[(
                "M20 33 C9 26 4 20.5 5.4 14 C6.8 7.6 14.6 5.8 20 12 C25.4 5.8 33.2 7.6 34.6 14 C36 20.5 31 26 20 33 Z",
                true,
            )],
            RED,
            None,
        ),
        // A cuff and a fist with its thumb raised.
        Emote::ThumbsUp => (
            &[
                ("M6 18 H12.5 V33 H6 Z", true),
                (
                    "M14.5 18 L20.6 7.2 C22 4.8 26.4 6 25.8 9.4 L24.6 15 H31.6 C34 15 35.6 17.2 34.9 19.4 L32 29.8 C31.4 31.6 30 32.6 28.2 32.6 H14.5 Z",
                    true,
                ),
            ],
            BLUE,
            None,
        ),
        // Squeezed-shut eyes and a wide open mouth on a round face.
        Emote::Laugh => (
            &[
                ("M11 16.5 Q14 12.5 17 16.5", false),
                ("M23 16.5 Q26 12.5 29 16.5", false),
                ("M10.5 21 H29.5 C29.5 27 25.5 31 20 31 C14.5 31 10.5 27 10.5 21 Z", true),
            ],
            INK,
            Some(GOLD),
        ),
        // A flame licking up to a point, leaning a little.
        Emote::Fire => (
            &[(
                "M21 3.5 C23 10 31 13.5 31 23.5 C31 30.5 26.2 35.5 20 35.5 C13.8 35.5 9 30.5 9 24 C9 18.5 12 15.5 14.6 12.4 C15 16.6 16.8 19 19 19.4 C19.6 13.6 18.4 9 21 3.5 Z",
                true,
            )],
            ORANGE,
            None,
        ),
        // Two palms meeting, with lines flying off.
        Emote::Clap => (
            &[
                (
                    "M9 33 L15.6 14.4 C16.6 11.8 20.4 12.6 19.8 15.4 L18.6 20.4 L24.6 8.8 C26 6.4 29.6 7.8 28.6 10.6 L23.4 24.8 C21.4 30.4 17.6 34.6 12.4 34.6 Z",
                    true,
                ),
                (
                    "M30 20 L35 17.5 M31 25.5 L36.5 25.5 M29 30.5 L33.5 33.5 M8 12 L5 7.5 M12.5 9.5 L12 4",
                    false,
                ),
            ],
            AMBER,
            None,
        ),
    }
}

/// The wheel's painter: GPUI primitives in window coordinates.
struct WheelPainter<'a> {
    window: &'a mut Window,
    app: &'a mut App,
}

impl WheelPainter<'_> {
    /// Fill a built path.
    fn fill(&mut self, b: PathBuilder, colour: Hsla) {
        if let Ok(path) = b.build() {
            self.window.paint_path(path, colour);
        }
    }

    /// A rounded rectangle in `fill`.
    fn fill_radii(&mut self, bounds: Bounds<Pixels>, radius: f32, fill: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: Corners::all(px(radius)),
            background: fill.into(),
            border_widths: Default::default(),
            border_color: clear(),
            border_style: Default::default(),
        });
    }

    /// A stamp's badge in `cell`: its disc and its mark.
    fn stamp(&mut self, cell: Bounds<Pixels>, stamp: Stamp) {
        let mut b = PathBuilder::fill();
        let r = px(f32::from(cell.size.width).min(f32::from(cell.size.height)) * 0.5);
        circle(&mut b, cell.center(), r);
        self.fill(b, stamp_colour(stamp));
        for part in stamp.mark() {
            paint_svg(self.window, part.d, cell, part.filled, 1.6, ink());
        }
    }

    /// Emote `e` in `cell`, `alpha` opaque.
    fn emote(&mut self, cell: Bounds<Pixels>, e: Emote, alpha: f32) {
        let (parts, colour, disc) = emote_art(e);
        if let Some(d) = disc {
            let mut b = PathBuilder::fill();
            let r = px(f32::from(cell.size.width).min(f32::from(cell.size.height)) * 0.44);
            circle(&mut b, cell.center(), r);
            self.fill(b, hsla(d).alpha(alpha));
        }
        for (d, filled) in parts {
            paint_svg(
                self.window,
                d,
                cell,
                *filled,
                2.6,
                hsla(colour).alpha(alpha),
            );
        }
    }

    /// `text` in `ink` on a pill in `fill`, centred at `at` horizontally and
    /// starting at `at` vertically.
    fn pill(&mut self, text: &str, at: GPoint<f32>, point_size: f32, fill: Hsla, ink: Hsla) {
        let run = TextRun {
            len: text.len(),
            font: self.window.text_style().font(),
            color: ink,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = self.window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            px(point_size),
            &[run],
            None,
        );
        let height = px(point_size * 1.2);
        let width = line.width() + px(16.0);
        let bounds = Bounds::new(
            point(px(at.x) - width / 2.0, px(at.y)),
            size(width, height + px(8.0)),
        );
        self.fill_radii(bounds, 6.0, fill);
        let _ = line.paint(
            point(bounds.origin.x + px(8.0), bounds.origin.y + px(4.0)),
            height,
            gpui::TextAlign::Left,
            None,
            self.window,
            self.app,
        );
    }

    /// The wheel: a disc with the stamps around its edge (a board's) and the
    /// emotes inside, the highlighted segment lit and named under it.
    fn wheel(&mut self, w: &Wheel) {
        let c = point(px(w.at.x), px(w.at.y));
        let edge = w.rings.edge();
        let mut disc = PathBuilder::fill();
        circle(&mut disc, c, px(edge));
        self.fill(disc, menu());
        if w.rings.is_board() {
            let mut ring = PathBuilder::stroke(px(1.0));
            circle(&mut ring, c, px(INNER));
            self.fill(ring, border());
        }
        let mut hole = PathBuilder::stroke(px(1.0));
        circle(&mut hole, c, px(HOLE));
        self.fill(hole, border());
        for (i, slot) in slots(w.rings).enumerate() {
            let (r0, r1, _, n) = ring_of(i, w.rings);
            let a = angle_of(i, w.rings);
            if w.hi == Some(i) {
                let mut b = PathBuilder::fill();
                b.add_polygon(
                    &sector(w.at, r0, r1, a, std::f32::consts::TAU / n as f32),
                    true,
                );
                self.fill(b, hover());
            }
            let mid = point(
                w.at.x + (r0 + r1) / 2.0 * a.sin(),
                w.at.y - (r0 + r1) / 2.0 * a.cos(),
            );
            let side = px((r1 - r0) * 0.62);
            let cell = Bounds::new(
                point(px(mid.x) - side / 2.0, px(mid.y) - side / 2.0),
                size(side, side),
            );
            match slot {
                Slot::Stamp(s) => self.stamp(cell, s),
                Slot::Emote(e) => self.emote(cell, e, 1.0),
            }
        }
        if let Some(name) = w.hi.and_then(|i| slots(w.rings).nth(i)).map(Slot::name) {
            self.pill(
                name,
                point(w.at.x, w.at.y + edge + 6.0),
                11.5,
                menu(),
                ink(),
            );
        }
    }

    /// The emote bursts on the page shown: a few copies of the reaction
    /// float up from their point and fade.
    fn bursts(
        &mut self,
        view: &ViewState,
        viewport: Viewport,
        clip: Bounds<Pixels>,
        emotes: &[figcraft_engine::board::EmoteBurst],
        page: NodeId,
    ) {
        for burst in emotes.iter().filter(|b| b.page == page) {
            let age = burst.age();
            if age >= EMOTE_SECS {
                continue;
            }
            let Some(at) = burst_at(view, viewport, clip, burst.x, burst.y) else {
                continue;
            };
            for (dx, delay) in COPIES {
                if age < delay {
                    continue;
                }
                let life = EMOTE_SECS - delay;
                let t = ((age - delay) / life).clamp(0.0, 1.0) as f32;
                let rise = 90.0 * t;
                let sway = 4.0 * (t * 9.0 + dx).sin();
                let side = 22.0 + 8.0 * (t * 4.0).min(1.0);
                let cell = Bounds::new(
                    point(
                        px(at.x + dx * t + sway - side / 2.0),
                        px(at.y - rise - side / 2.0),
                    ),
                    size(px(side), px(side)),
                );
                self.emote(cell, burst.emote, 1.0 - t * t);
            }
            if let Some(name) = &burst.by {
                let alpha = 1.0 - (age / EMOTE_SECS) as f32;
                self.pill(
                    name,
                    point(at.x, at.y + 20.0),
                    10.0,
                    menu().alpha(alpha),
                    ink(),
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// The stamp wheel layer: the wheel over the canvas while it is open, the
/// emote bursts, and the pointer handling that picks a segment.
///
/// A plain element rather than an entity, for the same reason the guides
/// layer is: it is drawn again whenever the canvas is, so its state lives in
/// a cell the canvas owns.
pub struct StampWheelLayer {
    /// The engine, shared with the canvas.
    session: Rc<RefCell<Session>>,
    /// The wheel's state between frames.
    state: Rc<RefCell<WheelState>>,
}

impl StampWheelLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(session: Rc<RefCell<Session>>, state: Rc<RefCell<WheelState>>) -> Self {
        Self { session, state }
    }

    /// The layer's element: the wheel and bursts, and the pointer handlers
    /// while the wheel is open.
    pub fn element(self) -> impl IntoElement {
        let mut layer = div()
            .id("stamp-wheel-layer")
            .debug_selector(|| "stamp-wheel-layer".to_string())
            .absolute()
            .size_full();
        if self.state.borrow().is_open() {
            let move_session = Rc::clone(&self.session);
            let move_state = Rc::clone(&self.state);
            let down_session = Rc::clone(&self.session);
            let down_state = Rc::clone(&self.state);
            layer = layer
                .on_mouse_move(move |event, window, cx| {
                    on_mouse_move(&move_session, &move_state, event, window, cx);
                })
                .on_mouse_down(MouseButton::Left, move |event, _window, cx| {
                    on_mouse_down(&down_session, &down_state, event, cx);
                });
        }
        let prepaint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        let paint_state = Rc::clone(&self.state);
        layer.child(
            canvas(
                move |bounds, _window, _app| {
                    prepaint_state.borrow_mut().viewport = Viewport::new(bounds);
                    bounds
                },
                move |bounds, _prepainted, window, app| {
                    paint(&paint_session, &paint_state, window, app, bounds);
                },
            )
            .absolute()
            .size_full(),
        )
    }
}

/// The pointer moved: the segment under it is highlighted.
fn on_mouse_move(
    _session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<WheelState>>,
    event: &MouseMoveEvent,
    _window: &mut Window,
    cx: &mut App,
) {
    let at = point(f32::from(event.position.x), f32::from(event.position.y));
    if state.borrow_mut().pointer_moved(at) {
        cx.stop_propagation();
    }
}

/// A click: the segment under it is placed, or the wheel closes.
fn on_mouse_down(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<WheelState>>,
    event: &MouseDownEvent,
    cx: &mut App,
) {
    let at = point(f32::from(event.position.x), f32::from(event.position.y));
    let Some(step) = state.borrow_mut().click(at) else {
        return;
    };
    apply(state, session, step);
    cx.stop_propagation();
}

/// Draw the wheel and the emote bursts.
fn paint(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<WheelState>>,
    window: &mut Window,
    app: &mut App,
    bounds: Bounds<Pixels>,
) {
    let (wheel, viewport) = {
        let state = state.borrow();
        (state.wheel, state.viewport)
    };
    let Ok(session) = session.try_borrow() else {
        return;
    };
    let Ok(ds) = session.ds() else {
        return;
    };
    let mut painter = WheelPainter { window, app };
    if let Some(w) = wheel {
        painter.wheel(&w);
    }
    painter.bursts(&ds.view, viewport, bounds, &ds.emotes, ds.page);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::Arc;

    use figcraft_doc::{BoardItem, Document};
    use gpui::size;

    /// A board document with a page, and the camera at its origin in a
    /// 1200x900 window.
    fn board_session() -> Rc<RefCell<Session>> {
        let mut session = Session::new();
        session
            .execute("file.newBoard", &json!({}))
            .expect("a board");
        let session = Rc::new(RefCell::new(session));
        set_view(&session);
        session
    }

    /// A design file with a page, and the same camera.
    fn design_session() -> Rc<RefCell<Session>> {
        let doc = Document::new("Project");
        let session = Rc::new(RefCell::new(Session::with_document(doc)));
        set_view(&session);
        session
    }

    fn set_view(session: &Rc<RefCell<Session>>) {
        let mut session = session.borrow_mut();
        let ds = session.ds_mut().expect("a document");
        ds.view.vw = 1200.0;
        ds.view.vh = 900.0;
        ds.view.cx = 0.0;
        ds.view.cy = 0.0;
        ds.view.zoom = 1.0;
    }

    /// The layer's bounds: the whole 1200x900 window.
    fn viewport() -> Viewport {
        Viewport::new(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
        ))
    }

    /// A wheel open at the window's middle, with the state to drive it.
    fn open_wheel(session: &Session) -> WheelState {
        let mut state = WheelState {
            viewport: viewport(),
            ..Default::default()
        };
        assert!(
            state.open(session, point(600.0, 450.0), true, Instant::now()),
            "the wheel opens on a document"
        );
        state
    }

    fn up(points: f32) -> GPoint<f32> {
        point(600.0, 450.0 - points)
    }

    // --- the model ---------------------------------------------------------

    #[test]
    fn the_segments_lie_on_their_rings() {
        assert_eq!(
            slot_at(point(0.0, 0.0), Rings::Board),
            None,
            "the middle cancels"
        );
        assert_eq!(
            slot_at(point(0.0, -100.0), Rings::Board),
            Some(0),
            "the stamps go round the outside, the first at the top"
        );
        assert_eq!(
            slot_at(point(0.0, -400.0), Rings::Board),
            Some(0),
            "past the edge still picks the stamp that way"
        );
        assert_eq!(
            slot_at(point(0.0, -50.0), Rings::Board),
            Some(Stamp::ALL.len()),
            "the emotes go round the inside"
        );
        let right = slot_at(point(100.0, 0.0), Rings::Board).expect("a segment");
        assert!(
            right > 0 && right < Stamp::ALL.len(),
            "clockwise from the top"
        );
        // A design file's wheel is the emotes alone: farther out is still the
        // emote that way.
        assert_eq!(slot_at(point(0.0, -50.0), Rings::Design), Some(0));
        assert_eq!(slot_at(point(0.0, -400.0), Rings::Design), Some(0));
        assert_eq!(
            click_at(point(0.0, -100.0), Rings::Design),
            None,
            "past its edge a click picks nothing"
        );
    }

    #[test]
    fn a_board_has_the_stamps_and_the_emotes_and_a_design_file_the_emotes() {
        assert_eq!(Rings::of(true), Rings::Board);
        assert_eq!(Rings::of(false), Rings::Design);
        assert_eq!(Rings::Board.count(), Stamp::ALL.len() + Emote::ALL.len());
        assert_eq!(Rings::Design.count(), Emote::ALL.len());
        assert!(slots(Rings::Board)
            .take(Stamp::ALL.len())
            .all(|s| matches!(s, Slot::Stamp(_))));
        assert!(slots(Rings::Design).all(|s| matches!(s, Slot::Emote(_))));
        assert_eq!(
            angle_of(0, Rings::Board),
            0.0,
            "the first segment's middle is straight up"
        );
    }

    #[test]
    fn a_pointer_move_highlights_the_segment_under_it() {
        let session = board_session();
        let session = session.borrow();
        let mut state = open_wheel(&session);
        state.pointer_moved(point(600.0, 450.0));
        assert_eq!(
            state.wheel.and_then(|w| w.hi),
            None,
            "the first move only records the pointer: opening under it highlights nothing"
        );
        state.pointer_moved(up(100.0));
        assert_eq!(
            state.wheel.and_then(|w| w.hi),
            Some(0),
            "over the first stamp"
        );
        state.pointer_moved(point(600.0, 450.0));
        assert_eq!(state.wheel.and_then(|w| w.hi), None, "back to the middle");
    }

    #[test]
    fn the_keys_move_the_highlight_and_wrap() {
        let session = board_session();
        let session = session.borrow();
        let mut state = open_wheel(&session);
        assert_eq!(state.key_down("arrowright"), Some(Step::Stay));
        assert_eq!(state.wheel.and_then(|w| w.hi), Some(0));
        assert!(state.keyed());
        state.key_down("arrowright");
        assert_eq!(state.wheel.and_then(|w| w.hi), Some(1));
        state.key_down("arrowleft");
        state.key_down("arrowleft");
        assert_eq!(
            state.wheel.and_then(|w| w.hi),
            Some(Rings::Board.count() - 1),
            "left from the first wraps to the last"
        );
        assert_eq!(
            state.key_down("enter"),
            Some(Step::Pick(Some(Rings::Board.count() - 1)))
        );
        assert_eq!(state.key_down("escape"), Some(Step::Pick(None)));
    }

    #[test]
    fn a_tap_leaves_the_wheel_open_and_a_hold_picks() {
        let session = board_session();
        let session = session.borrow();
        let now = Instant::now();
        let mut state = WheelState {
            viewport: viewport(),
            ..Default::default()
        };
        state.open(&session, point(600.0, 450.0), true, now);
        assert_eq!(
            state.release(now + Duration::from_millis(100)),
            Some(Step::Stay),
            "a quick tap with nothing picked leaves it open for a click"
        );
        // Held over a stamp: let go, it picks it.
        state.open(&session, point(600.0, 450.0), true, now);
        state.pointer_moved(point(600.0, 450.0));
        state.pointer_moved(up(100.0));
        assert_eq!(
            state.release(now + Duration::from_secs(1)),
            Some(Step::Pick(Some(0))),
            "a hold let go picks what it is on"
        );
        // Held in the middle: let go, it cancels.
        state.open(&session, point(600.0, 450.0), true, now);
        assert_eq!(
            state.release(now + Duration::from_secs(1)),
            Some(Step::Pick(None))
        );
    }

    #[test]
    fn a_click_outside_the_wheel_cancels() {
        let session = board_session();
        let session = session.borrow();
        let mut state = open_wheel(&session);
        assert_eq!(
            state.click(up(100.0)),
            Some(Step::Pick(Some(0))),
            "a click on a stamp picks it"
        );
        assert_eq!(
            state.click(up(400.0)),
            Some(Step::Pick(None)),
            "past the edge a click cancels"
        );
        assert_eq!(
            state.click(point(600.0, 450.0)),
            Some(Step::Pick(None)),
            "and so does the middle"
        );
    }

    #[test]
    fn switching_pages_closes_the_wheel() {
        let session = board_session();
        let state = {
            let session = session.borrow();
            let state = open_wheel(&session);
            assert!(
                !state.stale(&session),
                "it is fresh on the page it opened on"
            );
            state
        };
        session
            .borrow_mut()
            .execute("page.add", &json!({}))
            .expect("a second page");
        assert!(
            state.stale(&session.borrow()),
            "the wheel belongs to the page it opened on"
        );
    }

    // --- the commands ------------------------------------------------------

    #[test]
    fn a_stamp_is_placed_through_the_board_command() {
        let session = board_session();
        let steps = session
            .borrow()
            .ds()
            .expect("a document")
            .history
            .undo
            .len();
        let placed = place(&mut session.borrow_mut(), 0, (100.0, 100.0), Rings::Board);
        assert!(placed.is_some(), "board.stamp ran");
        let session = session.borrow();
        let ds = session.ds().expect("a document");
        let stamps = ds
            .doc
            .nodes()
            .filter(|n| matches!(n.board, Some(BoardItem::Stamp { .. })))
            .count();
        assert_eq!(stamps, 1, "the stamp is on the board");
        assert_eq!(ds.history.undo.len(), steps + 1, "one undo step");
    }

    #[test]
    fn an_emote_on_a_board_plays_without_an_undo_step() {
        let session = board_session();
        let (steps, doc) = {
            let session = session.borrow();
            let ds = session.ds().expect("a document");
            (ds.history.undo.len(), ds.doc.clone())
        };
        let played = place(
            &mut session.borrow_mut(),
            Stamp::ALL.len(),
            (50.0, 50.0),
            Rings::Board,
        );
        assert!(played.is_some(), "board.emote ran");
        let session = session.borrow();
        let ds = session.ds().expect("a document");
        assert_eq!(
            ds.emotes.last().map(|b| b.emote),
            Some(Emote::Heart),
            "the first emote is the heart"
        );
        assert_eq!(ds.history.undo.len(), steps, "an emote is no edit");
        assert!(
            Arc::ptr_eq(&ds.doc, &doc),
            "and it leaves the document alone"
        );
    }

    #[test]
    fn a_design_file_has_no_stamps_to_place() {
        let session = design_session();
        assert!(
            slots(Rings::Design).all(|s| matches!(s, Slot::Emote(_))),
            "a design file's wheel is the emotes alone"
        );
        place(&mut session.borrow_mut(), 0, (10.0, 10.0), Rings::Design);
        let session = session.borrow();
        let ds = session.ds().expect("a document");
        assert!(
            !ds.doc
                .nodes()
                .any(|n| matches!(n.board, Some(BoardItem::Stamp { .. }))),
            "nothing was stamped"
        );
    }

    #[test]
    fn bursts_that_land_past_the_screen_are_skipped() {
        let session = board_session();
        let session = session.borrow();
        let ds = session.ds().expect("a document");
        let clip = viewport().bounds();
        assert!(
            burst_at(&ds.view, viewport(), clip, 100.0, 100.0).is_some(),
            "one on the canvas shows"
        );
        for (x, y) in [
            (1e300, 0.0),
            (0.0, -1e300),
            (f64::MAX, f64::MAX),
            (1e7, 1e7),
            (-1e6, 50.0),
        ] {
            assert_eq!(
                burst_at(&ds.view, viewport(), clip, x, y),
                None,
                "({x}, {y}) shows nowhere on screen"
            );
        }
    }
}
