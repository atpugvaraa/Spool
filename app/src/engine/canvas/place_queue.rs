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
//! # What is not ported
//!
//! * `banner` and `draw`: the egui bar and the pointer's thumbnail are GPUI elements, and this
//!   slice is the queue they would drive.
//! * The thumbnail pipeline (`Thumb::Making` / `Decoding`, the texture, the worker thread and
//!   `Services::picture_thumbnail`): it is the frontend's image machinery. The queue keeps only
//!   what it needs from it, the next image's proportions ([`PlaceQueue::next_aspect`]), and the
//!   pure helpers are here ([`thumbnail_size`], [`aspect_of`], [`decoded`], [`as_stored`]).
//! * `file_bytes`: reading a queued file's contents needs the `base64` crate for a `data` file,
//!   which the app crate does not depend on.

use std::collections::VecDeque;

use figcraft_doc::NodeId;
use figcraft_geom::{Point, Rect};
use serde_json::{Value, json};

/// How far the pointer moves before a press is a drag (screen points).
pub const DRAG_PX: f32 = 4.0;
/// The thumbnail's longer side by the pointer (screen points).
pub const THUMB_PX: f32 = 64.0;
/// What the user is told when several images start waiting: figcraft's toast, in English.
pub const HINT: &str = "Click or drag to place each image, or click a shape to fill it. Escape cancels.";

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
        Some(PlaceCommand { id: "file.import", params })
    }

    /// The command that places every waiting image side by side in the middle of the view, in
    /// one step. `None` when none waits.
    pub fn all_command(&self) -> Option<PlaceCommand> {
        if self.files.is_empty() {
            return None;
        }
        let files = self.files.iter().cloned().collect::<Vec<_>>();
        Some(PlaceCommand { id: "file.import", params: json!({ "files": files }) })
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
    [(width * scale).round().max(1.0) as u32, (height * scale).round().max(1.0) as u32]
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
    let fits = w > 0 && h > 0 && w.checked_mul(h).and_then(|n| n.checked_mul(4)) == Some(rgba.len());
    let long = u32::try_from(w.max(h)).ok()?;
    let shaped = thumbnail_size(f64::from(image[0]), f64::from(image[1]), long).map(|s| s as usize) == size;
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
