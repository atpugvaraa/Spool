//! Comment pins on the canvas.
//!
//! Ported from figcraft's `crates/ui-egui/src/canvas/comments.rs`: the pins
//! that mark comment threads on the artboard, the clusters crowded pins gather
//! into, an area comment's wash, the draft pin, the pointer gestures that open,
//! drag and zoom them, and where a thread's popover sits beside its pin.
//!
//! # What a pin is
//!
//! A thread belongs to a page and has a position on it. Its pin is drawn with
//! the spot at the bubble's bottom-left corner, so the bubble hangs up and to
//! the right of the point it marks. Pins whose centres come closer than
//! [`CLUSTER_R`] gather into a cluster showing how many threads it holds;
//! clicking one zooms in until they come apart. The open thread's pin and a
//! pin being dragged always stand alone, on top.
//!
//! # The commands
//!
//! Every write goes through the engine, like everything else in Spool:
//!
//! | command | params |
//! |---|---|
//! | `comment.move` | `id`, `x`, `y` |
//! | `comment.zoom` | `ids` |
//!
//! Opening a thread is presentation state, not a document change.
//!
//! # What is not here
//!
//! The reference file also holds the egui widgets of the thread popover, the
//! draft composer, the @mention picker and the Comments panel. Those are UI
//! chrome rather than canvas painting: the panel lives in `panel_comments`, and
//! this layer keeps only the geometry a popover needs ([`popover_pos`],
//! [`popover_bounds`]). The reference's `rich_text` builds an egui `LayoutJob`
//! and is not portable; its user-facing strings go through figcraft's
//! translation system, while this port has no i18n dependency and writes
//! English directly ([`ago`], [`ago_long`]).

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::Comment;
use figcraft_engine::cmd::comment::{self as cc, Filter, Query, Sort};
use figcraft_engine::tools::ToolId;
use figcraft_engine::{Session, ViewState};
use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, CursorStyle, FocusHandle, Hitbox,
    HitboxBehavior, Hsla, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, ParentElement, PathBuilder, Pixels, Point as GPoint,
    SharedString, Styled, TextRun, Window,
};
use serde_json::json;

use super::{page_to_screen, px_point, screen_to_page, Viewport};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// A pin's size, in logical points.
const PIN: f32 = 28.0;

/// A thread popover's width, in logical points.
const POPOVER_W: f32 = 300.0;

/// Pins whose centres come closer than this (screen points) gather into a
/// cluster.
pub const CLUSTER_R: f32 = 24.0;

/// A press on your pin that moves further than this drags it.
const DRAG_SLOP: f32 = 3.0;

/// The accent: an open thread, a hovered pin, an area's outline.
const ACCENT_HEX: u32 = 0x0d99ff;

/// A stable colour per author, picked by [`author_slot`].
const AUTHOR_HEXES: [u32; 8] = [
    0x0d99ff, 0xf24822, 0x9747ff, 0x1abcfe, 0xf7b000, 0x14ae5c, 0xe03a3a, 0x7c5cff,
];

// ---------------------------------------------------------------------------
// The state
// ---------------------------------------------------------------------------

/// Comment UI state the canvas draws from.
///
/// The panel owns the rest of the comment UI; this is what a pin needs to know:
/// which thread is open, the draft being placed, the filter the pins obey, and
/// the drag in progress.
pub struct CommentState {
    /// The open thread.
    pub open: Option<u64>,
    /// A new comment being written at a page point.
    pub draft: Option<(f64, f64, String)>,
    /// The draft is about a region: its width and height from the draft's point.
    pub draft_area: Option<[f64; 2]>,
    /// What the pins show, and in what order.
    pub filter: Filter,
    pub sort: Sort,
    pub search: String,
    /// The thread whose row the pointer is over in the Comments panel (its area
    /// shows).
    pub panel_hover: Option<u64>,
    /// The pin being pressed or dragged.
    drag: Option<PinDrag>,
    /// Where the canvas is: the layer's own bounds.
    viewport: Viewport,
    /// The hitbox the pointer is captured on while a pin is dragged.
    hitbox: Option<Hitbox>,
}

impl Default for CommentState {
    fn default() -> Self {
        Self {
            open: None,
            draft: None,
            draft_area: None,
            filter: Filter::Open,
            sort: Sort::Date,
            search: String::new(),
            panel_hover: None,
            drag: None,
            viewport: Viewport::empty(),
            hitbox: None,
        }
    }
}

impl CommentState {
    /// A pin is being pressed or dragged.
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Show a thread (a pin click, the panel, keyboard navigation).
    pub fn show(&mut self, id: u64) {
        self.open = Some(id);
        self.draft = None;
    }

    /// Close the open thread and the draft.
    pub fn close(&mut self) {
        self.open = None;
        self.draft = None;
    }
}

/// A pin being pressed: dragged when it's yours and the pointer moves.
#[derive(Clone, Copy, Debug)]
struct PinDrag {
    id: u64,
    from: GPoint<f32>,
    /// The pointer's offset from the pin's spot.
    grab: GPoint<f32>,
    /// Where the pin's spot is now (screen).
    at: GPoint<f32>,
    mine: bool,
    moved: bool,
}

/// Start a new comment at a page point (the Comment tool's click).
pub fn start_draft(state: &mut CommentState, x: f64, y: f64) {
    start_draft_on(state, x, y, None);
}

/// Start a new comment at a page point, or with `area` (width, height) on the
/// region from that point (the Comment tool's drag).
pub fn start_draft_on(state: &mut CommentState, x: f64, y: f64, area: Option<[f64; 2]>) {
    state.close();
    state.draft = Some((x, y, String::new()));
    state.draft_area = area.filter(|[w, h]| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0);
}

// ---------------------------------------------------------------------------
// Pure helpers (tested below).
// ---------------------------------------------------------------------------

/// The `@query` being typed just before the cursor (`cursor` in chars): its
/// byte range, from the `@` to the cursor. None when the cursor isn't in one (a
/// mention starts the text or follows a non-alphanumeric character, stays on
/// one line and doesn't end in a space).
pub fn mention_query(text: &str, cursor: usize) -> Option<(usize, usize)> {
    let end = text
        .char_indices()
        .nth(cursor)
        .map_or(text.len(), |(b, _)| b);
    let before = text.get(..end)?;
    let at = before.rfind('@')?;
    let q = before.get(at + 1..)?;
    if q.contains('\n') || q.chars().count() > 40 || q.ends_with(char::is_whitespace) {
        return None;
    }
    let starts = before
        .get(..at)?
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_alphanumeric());
    starts.then_some((at, end))
}

/// The people (not `me`) whose name, or a word in it, starts with `query` (any
/// case).
pub fn mention_matches(people: &[String], query: &str, me: &str) -> Vec<String> {
    let q = query.to_lowercase();
    people
        .iter()
        .filter(|n| n.as_str() != me)
        .filter(|n| {
            let l = n.to_lowercase();
            l.starts_with(&q) || l.split_whitespace().any(|w| w.starts_with(&q))
        })
        .take(6)
        .cloned()
        .collect()
}

/// Replace the `@query` at `range` with `@name ` and return the cursor after it
/// (chars).
pub fn insert_mention(text: &mut String, range: (usize, usize), name: &str) -> usize {
    let (a, b) = range;
    if a > b || b > text.len() || !text.is_char_boundary(a) || !text.is_char_boundary(b) {
        return text.chars().count();
    }
    let ins = format!("@{name} ");
    text.replace_range(a..b, &ins);
    text.get(..a).map_or(0, |t| t.chars().count()) + ins.chars().count()
}

/// Group points closer than `r` to a group's centre (in order: each joins the
/// first group near enough, else starts one). Returns the groups as indexes.
pub fn cluster(points: &[GPoint<f32>], r: f32) -> Vec<Vec<usize>> {
    let mut groups: Vec<(Vec<usize>, (f32, f32))> = Vec::new();
    for (i, p) in points.iter().enumerate() {
        let near = groups.iter_mut().find(|(g, sum)| {
            let n = g.len() as f32;
            distance(point(sum.0 / n, sum.1 / n), *p) < r
        });
        match near {
            Some((g, sum)) => {
                g.push(i);
                sum.0 += p.x;
                sum.1 += p.y;
            }
            None => groups.push((vec![i], (p.x, p.y))),
        }
    }
    groups.into_iter().map(|(g, _)| g).collect()
}

/// Seconds since `t` (Unix seconds), given `now`; `None` for unknown or future
/// times.
fn age(t: u64, now: u64) -> Option<u64> {
    (t != 0 && now >= t).then(|| now - t)
}

/// "now", "5m", "3h", "2d", or a week count.
pub fn ago(created: u64, now: u64) -> String {
    let Some(d) = age(created, now) else {
        return String::new();
    };
    match d {
        0..60 => "now".into(),
        60..3600 => format!("{}m", d / 60),
        3600..86_400 => format!("{}h", d / 3600),
        86_400..604_800 => format!("{}d", d / 86_400),
        _ => format!("{}w", d / 604_800),
    }
}

/// "Just now", "5 minutes ago", "Yesterday", "3 weeks ago"…
pub fn ago_long(created: u64, now: u64) -> String {
    let Some(d) = age(created, now) else {
        return String::new();
    };
    match d {
        0..60 => "Just now".into(),
        60..3600 => plural(d / 60, "minute"),
        3600..86_400 => plural(d / 3600, "hour"),
        86_400..172_800 => "Yesterday".into(),
        172_800..604_800 => plural(d / 86_400, "day"),
        604_800..2_592_000 => plural(d / 604_800, "week"),
        2_592_000..31_536_000 => plural(d / 2_592_000, "month"),
        _ => plural(d / 31_536_000, "year"),
    }
}

fn plural(n: u64, unit: &str) -> String {
    if n == 1 {
        format!("1 {unit} ago")
    } else {
        format!("{n} {unit}s ago")
    }
}

/// A stable slot per author: the djb2 hash of the name, over the palette.
fn author_slot(name: &str) -> usize {
    let h = name
        .bytes()
        .fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
    h as usize % AUTHOR_HEXES.len()
}

/// A stable colour per author.
pub fn author_color(name: &str) -> Hsla {
    Hsla::from(rgb(AUTHOR_HEXES[author_slot(name)]))
}

/// An author's initials: the first letter of the first two words.
pub fn initials(name: &str) -> String {
    let mut out = String::new();
    for word in name.split_whitespace().take(2) {
        if let Some(c) = word.chars().next() {
            out.extend(c.to_uppercase());
        }
    }
    if out.is_empty() {
        "?".into()
    } else {
        out
    }
}

/// The popover's place next to a pin's spot, inside `bounds`.
pub fn popover_pos(anchor: GPoint<f32>, bounds: Bounds<f32>) -> GPoint<f32> {
    let mut p = point(anchor.x + PIN + 8.0, anchor.y - PIN);
    let right = bounds.origin.x + bounds.size.width;
    let bottom = bounds.origin.y + bounds.size.height;
    if p.x + POPOVER_W > right - 8.0 {
        p.x = (anchor.x - POPOVER_W - 8.0).max(bounds.origin.x + 8.0);
    }
    p.y = p.y.clamp(
        bounds.origin.y + 8.0,
        (bottom - 200.0).max(bounds.origin.y + 8.0),
    );
    p
}

/// Where a presenter's popovers go: beside the side panels in the player's
/// room, or over the whole `window` when that room is narrower than a popover.
pub fn popover_bounds(player: Bounds<f32>, window: Bounds<f32>) -> Bounds<f32> {
    if player.size.width >= POPOVER_W + 16.0 {
        player
    } else {
        window
    }
}

fn distance(a: GPoint<f32>, b: GPoint<f32>) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

fn contains(b: Bounds<f32>, p: GPoint<f32>) -> bool {
    p.x >= b.origin.x
        && p.y >= b.origin.y
        && p.x <= b.origin.x + b.size.width
        && p.y <= b.origin.y + b.size.height
}

fn centre(b: Bounds<f32>) -> GPoint<f32> {
    point(
        b.origin.x + b.size.width / 2.0,
        b.origin.y + b.size.height / 2.0,
    )
}

fn shift(b: Bounds<f32>, dx: f32, dy: f32) -> Bounds<f32> {
    Bounds::new(point(b.origin.x + dx, b.origin.y + dy), b.size)
}

fn inset(b: Bounds<f32>, d: f32) -> Bounds<f32> {
    Bounds::new(
        point(b.origin.x + d, b.origin.y + d),
        size(
            (b.size.width - 2.0 * d).max(0.0),
            (b.size.height - 2.0 * d).max(0.0),
        ),
    )
}

fn px_bounds(b: Bounds<f32>) -> Bounds<Pixels> {
    Bounds::new(
        point(px(b.origin.x), px(b.origin.y)),
        size(px(b.size.width), px(b.size.height)),
    )
}

// ---------------------------------------------------------------------------
// The pins
// ---------------------------------------------------------------------------

/// A pin: its spot is the bubble's bottom-left corner (screen).
#[derive(Clone, Debug)]
struct Pin {
    id: u64,
    author: String,
    resolved: bool,
    unread: bool,
    mine: bool,
    at: GPoint<f32>,
    /// An area comment's region (screen corners, the first at the pin's spot).
    area: Option<[GPoint<f32>; 4]>,
}

impl Pin {
    fn of(c: &Comment, me: &str, legacy_user: Option<&str>, at: GPoint<f32>) -> Self {
        Self {
            id: c.id,
            author: c.first.author.clone(),
            resolved: c.resolved,
            unread: c.is_unread(me),
            mine: figcraft_doc::is_user(&c.first.author, me, legacy_user),
            at,
            area: None,
        }
    }
}

/// Pins are visible with the Comment tool, or when View › Comments is on.
fn visible(session: &Rc<RefCell<Session>>, state: &Rc<RefCell<CommentState>>) -> bool {
    let state = state.borrow();
    let session = session.borrow();
    session.tool.tool == ToolId::Comment
        || session.ds().is_ok_and(|ds| ds.view.comments)
        || state.open.is_some()
        || state.draft.is_some()
}

/// The current page's pins (those the filter keeps, and the open thread's) in
/// drawing order: oldest first, the open one on top; a dragged pin sits under
/// the pointer.
fn pins(session: &Rc<RefCell<Session>>, state: &CommentState, viewport: Viewport) -> Vec<Pin> {
    let session = session.borrow();
    let Ok(ds) = session.ds() else {
        return Vec::new();
    };
    let me = cc::user_name(&session);
    let legacy = cc::legacy_default(&session, &me);
    let q = Query {
        page: Some(ds.page),
        filter: state.filter,
        ..Query::default()
    };
    let mut list = cc::query(&ds.doc, &q, &me, legacy);
    list.reverse();
    if let Some(c) = state
        .open
        .and_then(|o| ds.doc.comment(o))
        .filter(|c| c.page == ds.page && !list.iter().any(|x| x.id == c.id))
    {
        list.push(c);
    }
    list.sort_by_key(|c| state.open == Some(c.id));
    let drag = state.drag.filter(|d| d.moved);
    list.into_iter()
        .map(|c| {
            let (x, y) = c.position(&ds.doc);
            let spot = page_to_screen(&ds.view, viewport, x, y);
            let at = match drag {
                Some(d) if d.id == c.id => d.at,
                _ => spot,
            };
            // A dragged pin takes its area along.
            let area = c
                .area_corners(&ds.doc)
                .map(|q| q.map(|p| page_to_screen(&ds.view, viewport, p.x, p.y) + (at - spot)));
            Pin {
                area,
                ..Pin::of(c, &me, legacy, at)
            }
        })
        .collect()
}

/// What the canvas shows: single pins, and clusters of crowded ones (their
/// threads, spot).
enum Spot {
    One(Pin),
    Many(Vec<u64>, GPoint<f32>),
}

/// Pins, crowded ones gathered into clusters (the open and the dragged pin
/// always stand alone, on top).
fn spots(session: &Rc<RefCell<Session>>, state: &CommentState, viewport: Viewport) -> Vec<Spot> {
    let alone = |p: &Pin| state.open == Some(p.id) || state.drag.is_some_and(|d| d.id == p.id);
    let (solo, rest): (Vec<Pin>, Vec<Pin>) = pins(session, state, viewport)
        .into_iter()
        .partition(|p| alone(p));
    let centres: Vec<GPoint<f32>> = rest.iter().map(|p| centre(pin_rect(p.at))).collect();
    let mut out: Vec<Spot> = Vec::new();
    for g in cluster(&centres, CLUSTER_R) {
        let members: Vec<&Pin> = g.iter().filter_map(|i| rest.get(*i)).collect();
        match members.as_slice() {
            [one] => out.push(Spot::One((*one).clone())),
            many => {
                let n = many.len().max(1) as f32;
                let (mut sx, mut sy) = (0.0, 0.0);
                for p in many {
                    sx += p.at.x;
                    sy += p.at.y;
                }
                out.push(Spot::Many(
                    many.iter().map(|p| p.id).collect(),
                    point(sx / n, sy / n),
                ));
            }
        }
    }
    out.extend(solo.into_iter().map(Spot::One));
    out
}

fn pin_rect(at: GPoint<f32>) -> Bounds<f32> {
    Bounds::new(point(at.x, at.y - PIN), size(PIN, PIN))
}

/// A cluster's bubble: wide enough for its count.
fn cluster_rect(at: GPoint<f32>, n: usize) -> Bounds<f32> {
    let digits = n.to_string().len() as f32;
    Bounds::new(
        point(at.x, at.y - PIN),
        size(PIN + 7.0 * (digits - 1.0), PIN),
    )
}

/// A page box (x0, y0, x1, y1) as screen corners, clockwise from the top-left.
fn box_corners(
    view: &ViewState,
    viewport: Viewport,
    [x0, y0, x1, y1]: [f64; 4],
) -> [GPoint<f32>; 4] {
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| page_to_screen(view, viewport, x, y))
}

/// The regions that show now (screen corners), with the pointer at `hover`:
/// the one a Comment tool drag is marking out, the draft's, and those of the
/// open thread, the pin under the pointer and the thread under the pointer in
/// the Comments panel (also when its pin is in a cluster).
fn areas_with(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<CommentState>>,
    spots: &[Spot],
    hover: Option<GPoint<f32>>,
) -> Vec<[GPoint<f32>; 4]> {
    let state = state.borrow();
    let (view, viewport, overlay) = {
        let session = session.borrow();
        let Ok(ds) = session.ds() else {
            return Vec::new();
        };
        (
            ds.view.clone(),
            state.viewport,
            session.tool.overlay.comment_area,
        )
    };
    let mut out = Vec::new();
    if let Some(b) = overlay {
        out.push(box_corners(&view, viewport, b));
    }
    if let (Some((x, y, _)), Some([w, h])) = (&state.draft, state.draft_area) {
        out.push(box_corners(&view, viewport, [*x, *y, x + w, y + h]));
    }
    let mut shown = Vec::new();
    for spot in spots {
        if let Spot::One(p) = spot {
            if let Some(q) = p.area {
                if state.open == Some(p.id) || hover.is_some_and(|h| contains(pin_rect(p.at), h)) {
                    out.push(q);
                    shown.push(p.id);
                }
            }
        }
    }
    // The panel's row is the thread itself, wherever its pin is drawn.
    if let Some(id) = state.panel_hover {
        let session = session.borrow();
        if session.tool.tool == ToolId::Comment && !shown.contains(&id) {
            if let Ok(ds) = session.ds() {
                if let Some(q) = ds
                    .doc
                    .comment(id)
                    .filter(|c| c.page == ds.page)
                    .and_then(|c| c.area_corners(&ds.doc))
                {
                    out.push(q.map(|p| page_to_screen(&ds.view, viewport, p.x, p.y)));
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// Whether a pin is drawn hot: the open thread, or the one under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Emphasis {
    Normal,
    Hot,
}

fn white() -> Hsla {
    Hsla::from(rgb(0xffffff))
}

fn grey() -> Hsla {
    Hsla::from(rgb(0x969696))
}

fn dark() -> Hsla {
    Hsla::from(rgb(0x2c2c2c))
}

fn accent() -> Hsla {
    Hsla::from(rgb(ACCENT_HEX))
}

fn border() -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.12,
    }
}

fn shadow() -> Hsla {
    Hsla {
        h: 0.0,
        s: 0.0,
        l: 0.0,
        a: 0.16,
    }
}

/// The comment layer's painter: screen shapes in, GPUI primitives out.
struct PinPainter<'a> {
    window: &'a mut Window,
    app: &'a mut App,
}

impl PinPainter<'_> {
    /// A rounded rectangle in `fill`.
    fn quad(&mut self, bounds: Bounds<Pixels>, corner_radii: Corners<Pixels>, fill: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii,
            background: fill.into(),
            border_widths: Default::default(),
            border_color: Hsla {
                h: 0.0,
                s: 0.0,
                l: 1.0,
                a: 0.0,
            },
            border_style: Default::default(),
        });
    }

    /// A rectangle with one radius on every corner.
    fn fill_rect(&mut self, b: Bounds<f32>, radius: f32, fill: Hsla) {
        self.quad(px_bounds(b), Corners::all(px(radius)), fill);
    }

    /// A speech bubble: round on three corners, pointed at its spot.
    fn fill_bubble(&mut self, b: Bounds<f32>, fill: Hsla) {
        self.quad(
            px_bounds(b),
            Corners {
                top_left: px(14.0),
                top_right: px(14.0),
                bottom_right: px(14.0),
                bottom_left: px(0.0),
            },
            fill,
        );
    }

    /// A bubble with its one-point border: the border bubble, then the fill.
    fn bubble(&mut self, b: Bounds<f32>, fill: Hsla) {
        self.fill_bubble(b, border());
        self.fill_bubble(inset(b, 1.0), fill);
    }

    /// A circle: a square with a full radius.
    fn circle(&mut self, c: GPoint<f32>, r: f32, fill: Hsla) {
        self.fill_rect(
            Bounds::new(point(c.x - r, c.y - r), size(r * 2.0, r * 2.0)),
            r,
            fill,
        );
    }

    /// `text` centred at `center`, in `size` points.
    fn text(&mut self, text: &str, center: GPoint<f32>, size: f32, ink: Hsla) {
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
            px(size),
            &[run],
            None,
        );
        let w = f32::from(line.width());
        let at = point(px(center.x - w / 2.0), px(center.y - size * 0.6));
        let _ = line.paint(
            at,
            px(size * 1.2),
            gpui::TextAlign::Left,
            None,
            self.window,
            self.app,
        );
    }

    /// A check mark at `c`.
    fn check(&mut self, c: GPoint<f32>, ink: Hsla) {
        let mut path = PathBuilder::stroke(px(1.5));
        path.move_to(px_point(point(c.x - 3.0, c.y)));
        path.line_to(px_point(point(c.x - 1.0, c.y + 2.0)));
        path.line_to(px_point(point(c.x + 3.0, c.y - 2.0)));
        if let Ok(p) = path.build() {
            self.window.paint_path(p, ink);
        }
    }

    /// An area comment's region: a light wash with an accent outline.
    fn area(&mut self, corners: [GPoint<f32>; 4]) {
        let mut wash = PathBuilder::fill();
        wash.move_to(px_point(corners[0]));
        for c in &corners[1..] {
            wash.line_to(px_point(*c));
        }
        wash.line_to(px_point(corners[0]));
        if let Ok(p) = wash.build() {
            self.window.paint_path(p, accent().alpha(0.08));
        }
        let mut edge = PathBuilder::stroke(px(1.5));
        edge.move_to(px_point(corners[0]));
        for c in &corners[1..] {
            edge.line_to(px_point(*c));
        }
        edge.line_to(px_point(corners[0]));
        if let Ok(p) = edge.build() {
            self.window.paint_path(p, accent());
        }
    }

    /// One pin: the author's avatar in a bubble (accent when hot), a dot when
    /// unread, a check when resolved.
    fn pin(&mut self, r: Bounds<f32>, p: &Pin, emphasis: Emphasis) {
        self.fill_bubble(shift(r, 0.0, 1.0), shadow());
        let bubble = if matches!(emphasis, Emphasis::Hot) {
            accent()
        } else {
            white()
        };
        self.bubble(r, bubble);
        let fill = if p.resolved {
            grey()
        } else {
            author_color(&p.author)
        };
        self.circle(centre(r), 11.0, fill);
        self.text(&initials(&p.author), centre(r), 9.0, white());
        if p.unread {
            let c = point(r.origin.x + r.size.width - 2.0, r.origin.y + 2.0);
            self.circle(c, 4.5, white());
            self.circle(c, 3.5, accent());
        }
        if p.resolved {
            self.check(
                point(
                    r.origin.x + r.size.width - 3.0,
                    r.origin.y + r.size.height - 3.0,
                ),
                accent(),
            );
        }
    }

    /// A cluster: a stack of bubbles with the number of threads in it.
    fn cluster(&mut self, at: GPoint<f32>, n: usize, emphasis: Emphasis) {
        let r = cluster_rect(at, n);
        let back = shift(r, 3.0, -3.0);
        self.bubble(back, white());
        self.fill_bubble(shift(r, 0.0, 1.0), shadow());
        let bubble = if matches!(emphasis, Emphasis::Hot) {
            accent()
        } else {
            white()
        };
        self.bubble(r, bubble);
        let inner = inset(r, 3.0);
        self.fill_rect(inner, 11.0, dark());
        self.text(&n.to_string(), centre(inner), 11.0, white());
    }

    /// The draft pin: an accent bubble with a dot.
    fn draft(&mut self, at: GPoint<f32>) {
        let r = pin_rect(at);
        self.fill_bubble(r, accent());
        self.circle(centre(r), 3.0, white());
    }
}

/// The cursor over a pin or a cluster.
fn cursor_for(state: &CommentState, spots: &[Spot], at: GPoint<f32>) -> Option<CursorStyle> {
    if state.drag.is_some() {
        // GPUI spells the closed hand `ClosedHand`.
        return Some(CursorStyle::ClosedHand);
    }
    for spot in spots.iter().rev() {
        match spot {
            Spot::One(p) if contains(pin_rect(p.at), at) => {
                return Some(CursorStyle::PointingHand);
            }
            Spot::Many(ids, c) if contains(cluster_rect(*c, ids.len()), at) => {
                // GPUI has no zoom cursor: an open hand reads as "grab to
                // zoom in".
                return Some(CursorStyle::OpenHand);
            }
            _ => {}
        }
    }
    None
}

/// Draw the pins, clusters, areas and the draft pin.
fn paint(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<CommentState>>,
    window: &mut Window,
    app: &mut App,
) {
    if !visible(session, state) {
        return;
    }
    let Some(r) = read(session) else {
        return;
    };
    let viewport = state.borrow().viewport;
    let pointer = window.mouse_position();
    let at = point(f32::from(pointer.x), f32::from(pointer.y));
    let inside = viewport.contains(at);
    let hover = inside.then_some(at);
    let (spots, open, draft) = {
        let s = state.borrow();
        (spots(session, &s, viewport), s.open, s.draft.clone())
    };
    if inside {
        let style = {
            let s = state.borrow();
            cursor_for(&s, &spots, at)
        };
        if let Some(style) = style {
            let s = state.borrow();
            if let Some(h) = s.hitbox.as_ref() {
                window.set_cursor_style(style, h);
            }
        }
    }
    let mut painter = PinPainter { window, app };
    for q in areas_with(session, state, &spots, hover) {
        painter.area(q);
    }
    for spot in &spots {
        match spot {
            Spot::One(p) => {
                let hot = open == Some(p.id) || hover.is_some_and(|h| contains(pin_rect(p.at), h));
                let emphasis = if hot { Emphasis::Hot } else { Emphasis::Normal };
                painter.pin(pin_rect(p.at), p, emphasis);
            }
            Spot::Many(ids, at) => {
                let hot = hover.is_some_and(|h| contains(cluster_rect(*at, ids.len()), h));
                let emphasis = if hot { Emphasis::Hot } else { Emphasis::Normal };
                painter.cluster(*at, ids.len(), emphasis);
            }
        }
    }
    if let Some((x, y, _)) = &draft {
        painter.draft(page_to_screen(&r.view, viewport, *x, *y));
    }
}

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// What the layer reads from the session in one go.
struct Read {
    view: ViewState,
    tool: ToolId,
}

fn read(session: &Rc<RefCell<Session>>) -> Option<Read> {
    let session = session.borrow();
    let ds = session.ds().ok()?;
    Some(Read {
        view: ds.view.clone(),
        tool: session.tool.tool,
    })
}

/// The comment-pins layer: the pins over the artboard, and the gestures that
/// open, drag and zoom them.
///
/// A plain element rather than an entity, like the guides layer: it is drawn
/// again whenever the canvas is, so it must not be cached the way an entity's
/// element is. What it remembers between frames lives in the
/// [`CommentState`] the canvas owns.
pub struct CommentsLayer {
    session: Rc<RefCell<Session>>,
    focus: FocusHandle,
    state: Rc<RefCell<CommentState>>,
}

impl CommentsLayer {
    /// A layer over the canvas, reading the one session.
    pub fn new(
        session: Rc<RefCell<Session>>,
        focus: FocusHandle,
        state: Rc<RefCell<CommentState>>,
    ) -> Self {
        Self {
            session,
            focus,
            state,
        }
    }

    /// The layer's element: the pins, and the pointer handlers.
    pub fn element(self) -> impl IntoElement {
        let down_session = Rc::clone(&self.session);
        let down_focus = self.focus.clone();
        let down_state = Rc::clone(&self.state);
        let move_state = Rc::clone(&self.state);
        let up_session = Rc::clone(&self.session);
        let up_state = Rc::clone(&self.state);
        let prepaint_state = Rc::clone(&self.state);
        let paint_session = Rc::clone(&self.session);
        let paint_state = Rc::clone(&self.state);
        div()
            .id("comments-layer")
            .debug_selector(|| "comments-layer".to_string())
            .absolute()
            .size_full()
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                on_mouse_down(&down_session, &down_focus, &down_state, event, window, cx);
            })
            .on_mouse_move(move |event, window, cx| {
                on_mouse_move(&move_state, event, window, cx);
            })
            .on_mouse_up(MouseButton::Left, move |event, window, cx| {
                on_mouse_up(&up_session, &up_state, event, window, cx);
            })
            .child(
                canvas(
                    move |bounds, window, _app| {
                        // The layer's own hitbox: the pointer is captured on
                        // it while a pin is dragged, and the cursor is set on
                        // it.
                        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                        let mut state = prepaint_state.borrow_mut();
                        state.viewport = Viewport::new(bounds);
                        state.hitbox = Some(hitbox);
                        bounds
                    },
                    move |_bounds, _prepainted, window, app| {
                        paint(&paint_session, &paint_state, window, app);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// Run an engine command. There is no other write path.
fn run(session: &Rc<RefCell<Session>>, id: &str, params: serde_json::Value) {
    let mut session = session.borrow_mut();
    if let Err(error) = session.execute(id, &params) {
        eprintln!("spool_engine_command_failed id={id} error={error}");
    }
}

/// Take the pointer, so a drag that leaves the canvas still ends.
fn capture(state: &Rc<RefCell<CommentState>>, window: &mut Window) {
    let id = state.borrow().hitbox.as_ref().map(|h| h.id);
    if let Some(id) = id {
        window.capture_pointer(id);
    }
}

/// Open a thread, or close it when it's the open one.
fn toggle(state: &Rc<RefCell<CommentState>>, id: u64) {
    let mut state = state.borrow_mut();
    if state.open == Some(id) {
        state.close();
    } else {
        state.show(id);
    }
}

fn on_mouse_down(
    session: &Rc<RefCell<Session>>,
    focus: &FocusHandle,
    state: &Rc<RefCell<CommentState>>,
    event: &MouseDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    if !visible(session, state) {
        state.borrow_mut().drag = None;
        return;
    }
    let Some(r) = read(session) else {
        return;
    };
    let pos = point(f32::from(event.position.x), f32::from(event.position.y));
    let viewport = state.borrow().viewport;
    let spots = {
        let s = state.borrow();
        spots(session, &s, viewport)
    };
    for spot in spots.iter().rev() {
        match spot {
            Spot::One(p) if contains(pin_rect(p.at), pos) => {
                state.borrow_mut().drag = Some(PinDrag {
                    id: p.id,
                    from: pos,
                    grab: pos - p.at,
                    at: p.at,
                    mine: p.mine,
                    moved: false,
                });
                capture(state, window);
                focus.focus(window, cx);
                cx.stop_propagation();
                window.refresh();
                return;
            }
            Spot::Many(ids, at) if contains(cluster_rect(*at, ids.len()), pos) => {
                run(session, "comment.zoom", json!({ "ids": ids }));
                cx.stop_propagation();
                window.refresh();
                return;
            }
            _ => {}
        }
    }
    // A click elsewhere on the canvas closes an open thread (the Comment tool
    // then starts a draft).
    if state.borrow().open.is_some() {
        state.borrow_mut().close();
        if r.tool != ToolId::Comment {
            cx.stop_propagation();
        }
        window.refresh();
    }
}

fn on_mouse_move(
    state: &Rc<RefCell<CommentState>>,
    event: &MouseMoveEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(mut d) = state.borrow_mut().drag else {
        return;
    };
    let pos = point(f32::from(event.position.x), f32::from(event.position.y));
    d.moved |= d.mine && distance(pos, d.from) > DRAG_SLOP;
    if d.moved {
        d.at = pos - d.grab;
    }
    state.borrow_mut().drag = Some(d);
    if d.moved {
        // The canvas must not see this move: it would hover a layer under a
        // pin that is being dragged.
        cx.stop_propagation();
        window.refresh();
    }
}

fn on_mouse_up(
    session: &Rc<RefCell<Session>>,
    state: &Rc<RefCell<CommentState>>,
    _event: &MouseUpEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(d) = state.borrow_mut().drag.take() else {
        return;
    };
    window.release_pointer();
    if d.moved {
        if let Some(r) = read(session) {
            let viewport = state.borrow().viewport;
            let p = screen_to_page(&r.view, viewport, d.at);
            run(
                session,
                "comment.move",
                json!({ "id": d.id, "x": p.x, "y": p.y }),
            );
        }
    } else {
        toggle(state, d.id);
    }
    cx.stop_propagation();
    window.refresh();
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::Document;
    use gpui::{Context, Render, TestAppContext, VisualTestContext};

    // --- the pure helpers --------------------------------------------------

    #[test]
    fn near_points_gather_and_far_ones_stay_apart() {
        let points = [point(0.0, 0.0), point(10.0, 0.0), point(100.0, 100.0)];
        let groups = cluster(&points, CLUSTER_R);
        assert_eq!(groups.len(), 2, "two groups: {groups:?}");
        assert_eq!(groups[0], vec![0, 1], "the near pair");
        assert_eq!(groups[1], vec![2], "the far one alone");
    }

    #[test]
    fn a_pin_hangs_above_its_spot() {
        let r = pin_rect(point(100.0, 100.0));
        assert_eq!(r.origin, point(100.0, 72.0), "the spot is the bottom-left");
        assert_eq!(r.size, size(28.0, 28.0));
    }

    #[test]
    fn a_cluster_widens_with_its_count() {
        assert_eq!(cluster_rect(point(0.0, 0.0), 1).size.width, 28.0);
        assert_eq!(
            cluster_rect(point(0.0, 0.0), 12).size.width,
            35.0,
            "a second digit needs room"
        );
    }

    #[test]
    fn the_popover_sits_beside_the_pin() {
        let bounds = Bounds::new(point(0.0, 0.0), size(1200.0, 800.0));
        assert_eq!(
            popover_pos(point(100.0, 100.0), bounds),
            point(136.0, 72.0),
            "to the right of the pin and up from its spot"
        );
    }

    #[test]
    fn the_popover_flips_left_at_the_right_edge() {
        let bounds = Bounds::new(point(0.0, 0.0), size(1200.0, 800.0));
        let p = popover_pos(point(1100.0, 100.0), bounds);
        assert_eq!(p.x, 792.0, "no room on the right: it goes left");
    }

    #[test]
    fn the_popover_stays_inside_vertically() {
        let bounds = Bounds::new(point(0.0, 0.0), size(1200.0, 800.0));
        assert_eq!(popover_pos(point(100.0, 10.0), bounds).y, 8.0, "top edge");
        assert_eq!(
            popover_pos(point(100.0, 790.0), bounds).y,
            600.0,
            "bottom edge"
        );
    }

    #[test]
    fn a_narrow_player_falls_back_to_the_window() {
        let player = Bounds::new(point(0.0, 0.0), size(200.0, 400.0));
        let window = Bounds::new(point(0.0, 0.0), size(900.0, 700.0));
        assert_eq!(popover_bounds(player, window), window, "too narrow");
        let wide = Bounds::new(point(0.0, 0.0), size(800.0, 700.0));
        assert_eq!(popover_bounds(wide, window), wide, "wide enough");
    }

    #[test]
    fn ages_are_counted_from_now() {
        // Larger than every age subtracted below, so the test itself cannot overflow.
        let now = 2_000_000;
        assert_eq!(ago(0, now), "", "unknown time");
        assert_eq!(ago(now + 1, now), "", "a future time is unknown too");
        assert_eq!(ago(now, now), "now");
        assert_eq!(ago(now - 300, now), "5m");
        assert_eq!(ago(now - 7200, now), "2h");
        assert_eq!(ago(now - 172_800, now), "2d");
        assert_eq!(ago(now - 1_209_600, now), "2w");
    }

    #[test]
    fn long_ages_read_as_words() {
        // Larger than every age subtracted below, so the test itself cannot overflow.
        let now = 2_000_000;
        assert_eq!(ago_long(now, now), "Just now");
        assert_eq!(ago_long(now - 300, now), "5 minutes ago");
        assert_eq!(ago_long(now - 3600, now), "1 hour ago", "one hour");
        assert_eq!(ago_long(now - 90_000, now), "Yesterday");
        assert_eq!(ago_long(now - 1_209_600, now), "2 weeks ago");
    }

    #[test]
    fn initials_are_the_first_letters() {
        assert_eq!(initials("Aarav Gupta"), "AG");
        assert_eq!(initials("figma"), "F");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn an_author_keeps_its_colour() {
        assert_eq!(author_slot("Aarav"), author_slot("Aarav"));
        assert_ne!(author_slot("Aarav"), author_slot("Bea"));
    }

    #[test]
    fn a_mention_starts_at_an_at_after_a_space() {
        assert_eq!(mention_query("hi @aa", 6), Some((3, 6)));
        assert_eq!(mention_query("mail@aa", 7), None, "inside a word");
        assert_eq!(mention_query("hi @aa ", 7), None, "a space ends it");
    }

    #[test]
    fn names_match_by_word_or_prefix() {
        let people = vec![
            "Aarav Gupta".to_string(),
            "Bea".to_string(),
            "Aarav Bot".to_string(),
        ];
        assert_eq!(
            mention_matches(&people, "aar", "Bea"),
            vec!["Aarav Gupta", "Aarav Bot"]
        );
        assert_eq!(mention_matches(&people, "gu", "Bea"), vec!["Aarav Gupta"]);
        assert_eq!(
            mention_matches(&people, "be", "Bea"),
            Vec::<String>::new(),
            "you are not offered to yourself"
        );
    }

    #[test]
    fn inserting_a_mention_moves_the_cursor() {
        let mut text = String::from("hi @aa there");
        let at = insert_mention(&mut text, (3, 6), "Aarav");
        assert_eq!(text, "hi @Aarav  there");
        assert_eq!(at, 10, "the cursor is after the inserted name");
    }

    #[test]
    fn a_draft_area_must_be_positive() {
        let mut state = CommentState::default();
        start_draft_on(&mut state, 10.0, 20.0, Some([0.0, 5.0]));
        assert_eq!(state.draft_area, None);
        start_draft_on(&mut state, 10.0, 20.0, Some([5.0, 5.0]));
        assert_eq!(state.draft_area, Some([5.0, 5.0]));
        assert_eq!(state.draft, Some((10.0, 20.0, String::new())));
    }

    #[test]
    fn opening_a_thread_closes_the_draft() {
        let mut state = CommentState::default();
        start_draft(&mut state, 1.0, 2.0);
        state.show(7);
        assert_eq!(state.open, Some(7));
        assert!(state.draft.is_none());
        state.close();
        assert_eq!(state.open, None);
    }

    // --- the layer, in a real window ---------------------------------------

    /// The comments layer on its own, in a window.
    struct LayerView {
        session: Rc<RefCell<Session>>,
        state: Rc<RefCell<CommentState>>,
        focus: FocusHandle,
    }

    impl LayerView {
        fn new(
            session: Rc<RefCell<Session>>,
            state: Rc<RefCell<CommentState>>,
            cx: &mut Context<Self>,
        ) -> Self {
            Self {
                session,
                state,
                focus: cx.focus_handle(),
            }
        }
    }

    impl Render for LayerView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(WINDOW.0)).h(px(WINDOW.1)).child(
                CommentsLayer::new(self.session.clone(), self.focus.clone(), self.state.clone())
                    .element(),
            )
        }
    }

    /// The window the layer is drawn in.
    const WINDOW: (f32, f32) = (800.0, 600.0);

    /// The layer, drawn in a window of its own.
    fn open_layer(cx: &mut TestAppContext) -> (Rc<RefCell<CommentState>>, &mut VisualTestContext) {
        let doc = Document::new("Project");
        let session = Rc::new(RefCell::new(Session::with_document(doc)));
        {
            let mut session = session.borrow_mut();
            let ds = session.ds_mut().expect("a document");
            ds.view.vw = f64::from(WINDOW.0);
            ds.view.vh = f64::from(WINDOW.1);
        }
        let state = Rc::new(RefCell::new(CommentState::default()));
        let (view, window) = crate::engine::ui::test_window(cx, {
            let session = session.clone();
            let state = state.clone();
            move |_, cx| LayerView::new(session, state, cx)
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(WINDOW.0), px(WINDOW.1)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        (state, window)
    }

    #[gpui::test]
    fn the_layer_is_drawn_in_the_window(cx: &mut TestAppContext) {
        let (state, window) = open_layer(cx);
        let bounds = window
            .debug_bounds("comments-layer")
            .expect("the comments layer is laid out");
        assert_eq!(
            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            WINDOW,
            "the layer fills the window it is drawn in"
        );
        assert_eq!(
            state.borrow().viewport,
            Viewport::new(bounds),
            "and it knows where the canvas is, so it can draw on it"
        );
    }
}
