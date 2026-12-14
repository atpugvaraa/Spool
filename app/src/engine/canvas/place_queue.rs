//! Place queue: the images picked with Place image, placed one at a time.
//!
//! Ported from figcraft's `ui-egui/src/canvas/place_queue.rs`. Several images picked at once
//! wait in a queue: each click on the canvas places the next one there, a drag places it in the
//! box the drag spans at the image's proportions, and a click on a shape makes the image that
//! shape's fill. Escape drops the rest, and Place all places them all side by side in one step
//! (`file.import {files}`). An image leaves the queue only once it is placed: one that can't be
//! keeps its place, and the user is told why.
//!
//! # The model and the session
//!
//! [`PlaceQueue`] is the queue on its own: it holds the files, the press being held and what has
//! been placed, and [`PlaceQueue::next_command`] returns the engine command a placement would
//! run as data ([`PlaceCommand`]). The session integration below ([`start`], [`release`],
//! [`place_all`], [`queue_for`]) runs those commands through [`Session::execute`], the one write
//! path every other surface in the app uses, and takes an image out of the queue only when its
//! command succeeded.
//!
//! # Coordinates
//!
//! Window pixels are `[f32; 2]`; page points are [`Point`]. The press is kept in window pixels,
//! because whether a press is a click or a drag is measured on the screen ([`DRAG_PX`]); the
//! placement itself is in page points, which is what the engine speaks.
//!
//! # Drawing
//!
//! [`draw`] is the pointer's overlay while images wait: the box a drag spans (at the next
//! image's proportions), the outline of the shape a click would fill, and the next image's box
//! by the pointer with how many wait on its corner. It reads the session and the document and
//! writes neither; the clicks that place the images are the queue's own unit.
//!
//! # What is not ported
//!
//! * `banner`: the egui bar with Place all and Cancel is a GPUI banner element, not canvas
//!   paint, and this slice mounts only the paint.
//! * The thumbnail pipeline (`Thumb::Making` / `Decoding`, the texture, the worker thread and
//!   `Services::picture_thumbnail`): it is the frontend's image machinery. The queue keeps only
//!   what it needs from it, the next image's proportions ([`PlaceQueue::next_aspect`]), and the
//!   pure helpers are here ([`thumbnail_size`], [`aspect_of`], [`decoded`], [`as_stored`]).
//! * `file_bytes`: reading a queued file's contents needs the `base64` crate for a `data` file,
//!   which the app crate does not depend on.

use std::collections::VecDeque;

use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::Session;
use figcraft_geom::{Point, Rect};
use gpui::{point, px, size, Bounds, Hsla, Point as GPoint, SharedString, TextRun};
use serde_json::{json, Value};

use super::{page_point, Overlays};

/// How far the pointer moves before a press is a drag (screen points).
pub const DRAG_PX: f32 = 4.0;
/// The thumbnail's longer side by the pointer (screen points).
pub const THUMB_PX: f32 = 64.0;
/// Space between the pointer and the next image's box, in screen points.
const THUMB_GAP: f32 = 14.0;
/// The radius of the badge that counts the waiting images, in screen points.
const BADGE_RADIUS: f32 = 9.0;
/// The point size of the badge's count.
const BADGE_PT: f32 = 10.0;
/// The badge's line box, as a multiple of the point size.
const BADGE_LINE: f32 = 1.2;
/// What the user is told when several images start waiting: figcraft's toast, in English.
pub const HINT: &str =
    "Click or drag to place each image, or click a shape to fill it. Escape cancels.";

/// What a press let go on the canvas was, in page points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Gesture {
    /// A press let go within [`DRAG_PX`] of where it began, at `at` (the press's origin).
    Click { at: Point },
    /// A press dragged from `from` to `to`.
    Drag { from: Point, to: Point },
}

/// A command a placement runs, as data: the engine's id and params.
#[derive(Clone, Debug, PartialEq)]
pub struct PlaceCommand {
    /// The engine's command id: `file.import`.
    pub id: &'static str,
    /// Its parameters.
    pub params: Value,
}

/// The images still to place, for the file in front when they were picked.
pub struct PlaceQueue {
    /// The document's uid: the queue is dropped when another file comes in front.
    doc: u64,
    /// Each image as `file.import` takes it: a path, or a name and contents.
    files: VecDeque<Value>,
    /// Where the press that places the next image began (window pixels), while it is held.
    press: Option<[f32; 2]>,
    /// How many images were placed: the thumbnail's key.
    placed: usize,
    /// The next image's proportions (width over height), and how many were placed when they were
    /// read: they are the next image's while that count holds.
    aspect: Option<(usize, Option<f32>)>,
}

impl std::fmt::Debug for PlaceQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PlaceQueue")
            .field("doc", &self.doc)
            .field("waiting", &self.files.len())
            .field("press", &self.press)
            .field("placed", &self.placed)
            .field("aspect", &self.aspect)
            .finish()
    }
}

impl PlaceQueue {
    /// A queue for `files`, waiting to be placed in document `doc`; `None` when there are none.
    pub fn new(doc: u64, files: Vec<Value>) -> Option<Self> {
        (!files.is_empty()).then(|| Self {
            doc,
            files: files.into(),
            press: None,
            placed: 0,
            aspect: None,
        })
    }

    /// How many images wait to be placed.
    pub fn waiting(&self) -> usize {
        self.files.len()
    }

    /// Whether no image waits.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The document the images were picked for.
    pub fn doc(&self) -> u64 {
        self.doc
    }

    /// Whether the queue is still for the file in front: `front` is its uid, or `None` when
    /// nothing is being edited (Dev Mode, or no file).
    pub fn is_for(&self, front: Option<u64>) -> bool {
        Some(self.doc) == front
    }

    /// A press at `at` (window pixels) began: it places the next image when let go.
    ///
    /// Only called while the pointer is on the canvas, which is what "hovered" is in figcraft.
    pub fn press(&mut self, at: [f32; 2]) {
        self.press = Some(at);
    }

    /// The press was let go off the canvas: it places nothing.
    pub fn drop_press(&mut self) {
        self.press = None;
    }

    /// The press that places the next image, if one is held: where it began (window pixels).
    pub fn take_press(&mut self) -> Option<[f32; 2]> {
        self.press.take()
    }

    /// Where the press being held began (window pixels), if one is: the origin a drag preview
    /// measures from. Read-only, unlike [`PlaceQueue::take_press`].
    pub fn press_origin(&self) -> Option<[f32; 2]> {
        self.press
    }

    /// The command that places the next image for `gesture`, with `target` the layer a click
    /// fills. `None` when no image waits.
    pub fn next_command(&self, gesture: Gesture, target: Option<NodeId>) -> Option<PlaceCommand> {
        let file = self.files.front()?.clone();
        let params = match gesture {
            Gesture::Drag { from, to } => with_fields(
                file,
                [
                    ("x", json!(from.x)),
                    ("y", json!(from.y)),
                    ("drag", json!([to.x, to.y])),
                ],
            ),
            Gesture::Click { at } => match target {
                Some(shape) => with_fields(file, [("target", json!(shape))]),
                None => with_fields(file, [("x", json!(at.x)), ("y", json!(at.y))]),
            },
        };
        Some(PlaceCommand {
            id: "file.import",
            params,
        })
    }

    /// The command that places every waiting image side by side in the middle of the view, in
    /// one step. `None` when none waits.
    pub fn all_command(&self) -> Option<PlaceCommand> {
        if self.files.is_empty() {
            return None;
        }
        let files = self.files.iter().cloned().collect::<Vec<_>>();
        Some(PlaceCommand {
            id: "file.import",
            params: json!({ "files": files }),
        })
    }

    /// The command for the next image succeeded: it leaves the queue. Whether the queue is now
    /// empty, and should be dropped.
    pub fn placed(&mut self) -> bool {
        self.files.pop_front();
        self.placed += 1;
        self.files.is_empty()
    }

    /// Drop the images still waiting; whether there were any.
    pub fn cancel(&mut self) -> bool {
        let had = !self.files.is_empty();
        self.files.clear();
        had
    }

    /// The next image's proportions (width over height), once read.
    pub fn next_aspect(&self) -> Option<f32> {
        match self.aspect {
            Some((placed, aspect)) if placed == self.placed => aspect,
            _ => None,
        }
    }

    /// The next image's thumbnail is being made: its proportions stay unread until
    /// [`PlaceQueue::read_aspect`]. figcraft's `hold_thumbnail` without the sender.
    pub fn hold_thumbnail(&mut self) {
        self.aspect = Some((self.placed, None));
    }

    /// The next image's thumbnail was made, its proportions `aspect`.
    pub fn read_aspect(&mut self, aspect: Option<f32>) {
        self.aspect = Some((self.placed, aspect));
    }
}

/// `file` with `fields` set: the params `file.import` places it by.
fn with_fields(mut file: Value, fields: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    if let Value::Object(map) = &mut file {
        for (key, value) in fields {
            map.insert(key.to_owned(), value);
        }
    }
    file
}

/// Whether a press from `from` to `to` (window pixels) is a drag rather than a click.
pub fn dragged(from: [f32; 2], to: [f32; 2]) -> bool {
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    (dx * dx + dy * dy).sqrt() > DRAG_PX
}

/// The box a drag from `from` to `to` places an image of proportions `aspect` (width over
/// height) in: the engine's [`figcraft_engine::cmd::create::drag_box`], which places it. Without
/// proportions, the dragged area itself.
///
/// figcraft passes screen points and gets an egui rectangle back, for the preview; here the
/// caller decides the space ([`Point`] is both) and gets the engine's [`Rect`].
pub fn drag_box(from: Point, to: Point, aspect: Option<f32>) -> Rect {
    figcraft_engine::cmd::create::drag_box(from, to, aspect.map_or(0.0, f64::from))
}

/// The size a picture `width` × `height` pixels is drawn at, at most `side` pixels on its longer
/// side: scaled to fit, each side rounded to whole pixels. A platform decoder draws a thumbnail
/// at this size.
pub fn thumbnail_size(width: f64, height: f64, side: u32) -> [u32; 2] {
    let scale = (f64::from(side.max(1)) / width.max(height).max(1.0)).min(1.0);
    [
        (width * scale).round().max(1.0) as u32,
        (height * scale).round().max(1.0) as u32,
    ]
}

/// The proportions (width over height) of a picture [width, height] pixels large.
pub fn aspect_of([w, h]: [u32; 2]) -> f32 {
    w as f32 / h.max(1) as f32
}

/// The size of a picture the platform decoded, if it can be shown: its pixels must fill its
/// size, and it must be the image `image` ([width, height]) at that size ([`thumbnail_size`]) —
/// a decoder that applied an orientation draws it turned, and it is refused.
///
/// figcraft's returns the egui image; here it returns the validated size, and the caller makes
/// the texture.
pub fn decoded(size: [usize; 2], rgba: &[u8], image: [u32; 2]) -> Option<[usize; 2]> {
    let [w, h] = size;
    let fits =
        w > 0 && h > 0 && w.checked_mul(h).and_then(|n| n.checked_mul(4)) == Some(rgba.len());
    let long = u32::try_from(w.max(h)).ok()?;
    let shaped =
        thumbnail_size(f64::from(image[0]), f64::from(image[1]), long).map(|s| s as usize) == size;
    (fits && shaped).then_some(size)
}

/// JPEG `bytes` without their EXIF segments: the orientation in them is one the engine doesn't
/// apply, but another decoder may. Any other image as it is.
pub fn as_stored(bytes: &[u8]) -> Vec<u8> {
    if !bytes.starts_with(&[0xFF, 0xD8]) {
        return bytes.to_vec();
    }
    let mut out = bytes[..2].to_vec();
    let mut at = 2;
    // The segments before the picture: a marker, then a length that counts itself.
    while let Some(&[0xFF, marker, hi, lo]) = bytes.get(at..at + 4) {
        if matches!(marker, 0xDA | 0xD9 | 0xFF) {
            break;
        }
        let len = usize::from(u16::from_be_bytes([hi, lo]));
        let Some(segment) = bytes.get(at..at + 2 + len).filter(|_| len >= 2) else {
            break;
        };
        if !(marker == 0xE1 && segment[4..].starts_with(b"Exif\0")) {
            out.extend_from_slice(segment);
        }
        at += 2 + len;
    }
    out.extend_from_slice(&bytes[at..]);
    out
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// The next image's box by the pointer: its proportions ([`PlaceQueue::next_aspect`]) within a
/// [`THUMB_PX`] square, or the plain thumbnail box while they are unread.
///
/// figcraft scales the made thumbnail's texture to the box; the thumbnail pipeline is not
/// ported, so the box itself is drawn at the proportions the queue has read.
pub fn thumb_size(aspect: Option<f32>) -> [f32; 2] {
    match aspect.filter(|a| a.is_finite() && *a > 0.0) {
        Some(a) if a >= 1.0 => [THUMB_PX, THUMB_PX / a],
        Some(a) => [THUMB_PX * a, THUMB_PX],
        None => [THUMB_PX, THUMB_PX * 0.75],
    }
}

/// The layer under `at` (page) that a click fills with the next image: one that takes an image
/// fill ([`figcraft_engine::cmd::create::accepts_image_fill`]), except a frame (the image goes
/// over it), text and a line. A shape inside a boolean draws only as part of it: the outermost
/// boolean around it takes the image.
pub fn shape_at(session: &Session, doc: &Document, page: NodeId, at: Point) -> Option<NodeId> {
    let zoom = session.ds().ok()?.view.zoom.max(1e-6);
    let hit = session.hit_pick(doc, page, at, 2.0 / zoom, true)?;
    let boolean = |a: &&NodeId| {
        doc.node(**a)
            .is_some_and(|n| matches!(n.kind, NodeKind::BooleanOp { .. }))
    };
    let id = doc
        .ancestors(hit)
        .iter()
        .rev()
        .find(boolean)
        .copied()
        .unwrap_or(hit);
    let kind = &doc.node(id)?.kind;
    let fills = figcraft_engine::cmd::create::accepts_image_fill(kind)
        && !kind.is_frame_like()
        && !matches!(kind, NodeKind::Text(_) | NodeKind::Line);
    fills.then_some(id)
}

/// The place queue's pointer overlay: the box a drag spans (at the next image's proportions),
/// the shape a click would fill, the next image's box by the pointer and how many wait on its
/// corner.
///
/// `at` is the pointer in window pixels. The document and the session are only read.
pub(super) fn draw(
    ov: &mut Overlays<'_>,
    session: &Session,
    doc: &Document,
    page: NodeId,
    queue: &PlaceQueue,
    at: GPoint<f32>,
) {
    let pal = ov.pal;
    let aspect = queue.next_aspect();
    match queue
        .press_origin()
        .filter(|from| dragged(*from, [at.x, at.y]))
    {
        Some(from) => {
            let b = drag_box(
                Point::new(f64::from(from[0]), f64::from(from[1])),
                Point::new(f64::from(at.x), f64::from(at.y)),
                aspect,
            );
            let r = Bounds::new(
                point(px(b.x0 as f32), px(b.y0 as f32)),
                size(px((b.x1 - b.x0) as f32), px((b.y1 - b.y0) as f32)),
            );
            ov.stroke_box(r, 1.0, pal.accent);
        }
        None => {
            let p = page_point(&ov.view, ov.viewport, at);
            if let Some(id) = shape_at(session, doc, page, p) {
                if let Some(b) = doc.world_bounds(id) {
                    // Outside the layer: the outline marks what a click fills without covering it.
                    let r = ov.rect(b.x0, b.y0, b.x1, b.y1).dilate(px(1.5));
                    ov.stroke_box(r, 1.5, pal.accent);
                }
            }
        }
    }
    let [w, h] = thumb_size(aspect);
    let r = Bounds::new(
        point(px(at.x + THUMB_GAP), px(at.y + THUMB_GAP)),
        size(px(w), px(h)),
    );
    ov.fill_radii(r, 2.0, pal.panel);
    ov.stroke_box(r, 1.0, pal.ink_soft);
    waiting_badge(
        ov,
        &queue.waiting().to_string(),
        point(f32::from(r.right()), f32::from(r.top())),
        pal.accent,
        pal.white,
    );
}

/// The waiting-count badge: `text` centred in a disc of `fill` at `center`.
fn waiting_badge(ov: &mut Overlays<'_>, text: &str, center: GPoint<f32>, fill: Hsla, ink: Hsla) {
    ov.dot(center, BADGE_RADIUS, fill, None);
    let height = BADGE_PT * BADGE_LINE;
    let run = TextRun {
        len: text.len(),
        font: ov.window.text_style().font(),
        color: ink.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let line = ov.window.text_system().shape_line(
        SharedString::from(text.to_owned()),
        px(BADGE_PT),
        &[run],
        None,
    );
    let w = f32::from(line.width());
    let _ = line.paint(
        point(px(center.x - w / 2.0), px(center.y - height / 2.0)),
        px(height),
        gpui::TextAlign::Left,
        None,
        ov.window,
        ov.app,
    );
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_engine::params::id_of;
    use serde_json::json;

    fn id(v: Value) -> NodeId {
        id_of(&v["id"]).expect("a command returns an id")
    }

    #[test]
    fn a_thumbnail_keeps_its_proportions_within_the_box() {
        assert_eq!(thumb_size(None), [THUMB_PX, THUMB_PX * 0.75]);
        assert_eq!(thumb_size(Some(2.0)), [THUMB_PX, THUMB_PX / 2.0]);
        assert_eq!(thumb_size(Some(0.5)), [THUMB_PX / 2.0, THUMB_PX]);
        assert_eq!(thumb_size(Some(1.0)), [THUMB_PX, THUMB_PX]);
        assert_eq!(
            thumb_size(Some(0.0)),
            [THUMB_PX, THUMB_PX * 0.75],
            "an unreadable proportion falls back to the plain box"
        );
        assert_eq!(thumb_size(Some(f32::NAN)), [THUMB_PX, THUMB_PX * 0.75]);
    }

    #[test]
    fn a_shape_takes_the_image_but_a_frame_or_text_does_not() {
        let mut s = Session::new();
        let r = id(s
            .execute(
                "shape.rectangle",
                &json!({"x": 0, "y": 0, "width": 100, "height": 100}),
            )
            .expect("a rectangle can be created"));
        s.execute(
            "frame.create",
            &json!({"x": 200, "y": 0, "width": 100, "height": 100}),
        )
        .expect("a frame can be created");
        s.execute(
            "text.create",
            &json!({"text": "Text", "x": 400, "y": 0, "width": 100}),
        )
        .expect("a text can be created");
        let doc = s.doc().expect("the session has a document");
        let page = s.page().expect("the session has a page");
        assert_eq!(
            shape_at(&s, doc, page, Point::new(50.0, 50.0)),
            Some(r),
            "a shape takes the image as its fill"
        );
        assert_eq!(
            shape_at(&s, doc, page, Point::new(250.0, 50.0)),
            None,
            "a frame does not: the image goes over it"
        );
        assert_eq!(
            shape_at(&s, doc, page, Point::new(405.0, 5.0)),
            None,
            "text does not take an image fill"
        );
    }

    #[test]
    fn a_boolean_takes_the_image_as_the_outermost_one() {
        let mut s = Session::new();
        let a = id(s
            .execute(
                "shape.rectangle",
                &json!({"x": 0, "y": 0, "width": 80, "height": 80}),
            )
            .expect("a rectangle can be created"));
        let b = id(s
            .execute(
                "shape.rectangle",
                &json!({"x": 40, "y": 40, "width": 80, "height": 80}),
            )
            .expect("a second rectangle can be created"));
        let union = id(s
            .execute("bool.union", &json!({"ids": [a, b]}))
            .expect("two rectangles can be united"));
        let doc = s.doc().expect("the session has a document");
        let page = s.page().expect("the session has a page");
        assert_eq!(
            shape_at(&s, doc, page, Point::new(60.0, 60.0)),
            Some(union),
            "the boolean around the hit takes the image, not the shape inside it"
        );
    }
}
