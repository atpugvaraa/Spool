//! A video fill's play, scrub and time controls in the fill picker. They preview the video on the
//! canvas, one frame at a time through the video decoder, on a display copy of the document: the
//! document, its undo history and the file don't change, and the preview ends when the picker
//! closes or shows another paint.
//!
//! Ported from figcraft's `ui-egui/src/widgets/video_fill.rs`. The model is the reference's: the
//! preview's clock, the frame it shows and the display copy it hands the canvas. The controls are
//! a GPUI element and are not drawn yet.

use std::sync::Arc;

use figcraft_doc::color::{PaintKind, Playhead};
use figcraft_doc::{Document, NodeId};

/// The paint list a preview targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paints {
    /// The layer's fills.
    Fills,
    /// The layer's strokes.
    Strokes,
}

/// Whether a video starts over at its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repeat {
    /// It starts over at its end.
    Loop,
    /// It stops at its end.
    Once,
}

/// How finely a time reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    /// Whole seconds.
    Seconds,
    /// Tenths of a second.
    Tenths,
}

/// The picker's preview of a video fill.
#[derive(Clone)]
pub struct VideoPreview {
    /// The layers and the paint previewed (the picker's target).
    pub ids: Vec<NodeId>,
    /// Which paint list of the layers.
    pub paints: Paints,
    /// The paint's place in that list.
    pub index: usize,
    /// The video previewed: another file starts over.
    pub image: String,
    /// Seconds in while paused; while playing, seconds in at `since`.
    pub at: f64,
    /// The UI clock when it started playing; `None` while paused.
    pub since: Option<f64>,
    /// The display copy showing: the document it was made from, the seconds it shows and the copy.
    pub shown: Option<(Arc<Document>, f64, Arc<Document>)>,
    /// The same for Motion's evaluated page, kept so an unchanged frame hands the renderer the
    /// same document.
    pub over_motion: Option<(Arc<Document>, f64, Arc<Document>)>,
    /// Drawn by the picker this frame; one it didn't draw has ended.
    pub seen: bool,
}

impl VideoPreview {
    /// A preview of `index`'s paint of `ids`, just started.
    pub fn new(ids: &[NodeId], paints: Paints, index: usize, image: &str) -> Self {
        Self {
            ids: ids.to_vec(),
            paints,
            index,
            image: image.to_string(),
            at: 0.0,
            since: None,
            shown: None,
            over_motion: None,
            seen: true,
        }
    }

    /// Whether this preview is for the same target.
    pub fn previews(&self, ids: &[NodeId], paints: Paints, index: usize, image: &str) -> bool {
        self.ids == ids && self.paints == paints && self.index == index && self.image == image
    }

    /// Seconds in at UI clock `now` for a video `total` seconds long, and whether it plays on:
    /// it starts over at its end when it loops, else it stops there.
    pub fn time(&self, now: f64, total: f64, repeat: Repeat) -> (f64, bool) {
        let Some(since) = self.since else {
            return (self.at.clamp(0.0, total), false);
        };
        let raw = (self.at + (now - since).max(0.0)).max(0.0);
        match repeat {
            Repeat::Loop => (raw.rem_euclid(total), true),
            Repeat::Once if raw >= total => (total, false),
            Repeat::Once => (raw, true),
        }
    }
}

/// The middle of the frame showing `at` seconds into a video `total` seconds long whose frames
/// show `frame` seconds each: one time per frame, so a copy is made only when the frame changes.
pub fn frame_secs(at: f64, total: f64, frame: f64) -> f64 {
    let last = ((total / frame).ceil() - 1.0).max(0.0);
    let i = (at / frame).floor().clamp(0.0, last);
    ((i + 0.5) * frame).min(total)
}

/// `base` with the previewed paints held `secs` into their video.
pub fn display(base: &Document, preview: &VideoPreview, secs: f64) -> Arc<Document> {
    let mut doc = base.clone();
    for id in &preview.ids {
        let Ok(node) = doc.get_mut(*id) else {
            continue;
        };
        let paints = match preview.paints {
            Paints::Fills => &mut node.fills,
            Paints::Strokes => &mut node.strokes,
        };
        let Some(PaintKind::Image(img)) = paints.get_mut(preview.index).map(|p| &mut p.kind) else {
            continue;
        };
        if img.image == preview.image {
            img.video.playhead = Some(Playhead {
                offset: secs,
                playing: false,
            });
        }
    }
    Arc::new(doc)
}

/// Below this length, the readout shows tenths of a second, or a short clip reads
/// `0:00 / 0:00`.
pub const TENTHS_BELOW: f64 = 10.0;

/// `m:ss` (`h:mm:ss` from an hour), whole seconds; `m:ss.t` with `tenths`. Rounded down, so the
/// time never reads past the frame showing.
pub fn clock_text(secs: f64, precision: Precision) -> String {
    let t = if secs.is_finite() {
        (secs.max(0.0) * 10.0).floor() as u64
    } else {
        0
    };
    let (s, d) = (t / 10, t % 10);
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    match () {
        _ if h > 0 => format!("{h}:{m:02}:{s:02}"),
        _ if precision == Precision::Tenths => format!("{m}:{s:02}.{d}"),
        _ => format!("{m}:{s:02}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(at: f64, since: Option<f64>) -> VideoPreview {
        let mut p = VideoPreview::new(&[], Paints::Fills, 0, "video");
        p.at = at;
        p.since = since;
        p
    }

    #[test]
    fn a_paused_preview_keeps_its_time_within_the_clip() {
        assert_eq!(
            preview(2.0, None).time(50.0, 10.0, Repeat::Once),
            (2.0, false)
        );
        assert_eq!(
            preview(-2.0, None).time(50.0, 10.0, Repeat::Once),
            (0.0, false)
        );
        assert_eq!(
            preview(20.0, None).time(50.0, 10.0, Repeat::Once),
            (10.0, false)
        );
    }

    #[test]
    fn a_playing_preview_advances_with_the_clock() {
        assert_eq!(
            preview(1.0, Some(10.0)).time(12.5, 10.0, Repeat::Once),
            (3.5, true)
        );
        assert_eq!(
            preview(1.0, Some(20.0)).time(12.5, 10.0, Repeat::Once),
            (1.0, true),
            "a clock that went back does not take time away"
        );
    }

    #[test]
    fn a_looping_video_wraps_and_a_one_shot_stops_at_its_end() {
        assert_eq!(
            preview(9.0, Some(0.0)).time(4.0, 10.0, Repeat::Loop),
            (3.0, true)
        );
        assert_eq!(
            preview(9.0, Some(0.0)).time(4.0, 10.0, Repeat::Once),
            (10.0, false)
        );
    }

    #[test]
    fn a_frame_reads_from_its_middle() {
        assert_eq!(frame_secs(0.0, 10.0, 0.5), 0.25);
        assert_eq!(frame_secs(0.6, 10.0, 0.5), 0.75);
        assert_eq!(frame_secs(9.9, 10.0, 0.5), 9.75, "the last frame's middle");
        assert_eq!(frame_secs(1.0, 1.0, 0.5), 0.75);
    }

    #[test]
    fn a_time_reads_as_minutes_and_seconds() {
        assert_eq!(clock_text(0.0, Precision::Seconds), "0:00");
        assert_eq!(clock_text(5.9, Precision::Seconds), "0:05", "rounded down");
        assert_eq!(clock_text(5.9, Precision::Tenths), "0:05.9");
        assert_eq!(clock_text(61.0, Precision::Seconds), "1:01");
        assert_eq!(clock_text(3600.0, Precision::Seconds), "1:00:00");
        assert_eq!(clock_text(3661.0, Precision::Seconds), "1:01:01");
        assert_eq!(clock_text(-1.0, Precision::Tenths), "0:00.0");
        assert_eq!(clock_text(f64::NAN, Precision::Seconds), "0:00");
    }

    #[test]
    fn a_preview_only_matches_its_own_target() {
        let ids = [NodeId(1)];
        let p = VideoPreview::new(&ids, Paints::Fills, 2, "video");
        assert!(p.previews(&ids, Paints::Fills, 2, "video"));
        assert!(!p.previews(&ids, Paints::Strokes, 2, "video"));
        assert!(!p.previews(&ids, Paints::Fills, 1, "video"));
        assert!(!p.previews(&ids, Paints::Fills, 2, "other"));
        assert!(!p.previews(&[], Paints::Fills, 2, "video"));
    }
}
