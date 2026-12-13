//! Videos in the player: video actions (play, pause, mute, skip) move a layer's playhead on the
//! player's copy, and video triggers (after video ends, video reaches a time) fire as its video
//! comes round. Videos play from when their screen shows, or their overlay opens; the player's
//! clock for them is the presenter's media clock. No sound is played: mute is state only.
//!
//! Ported from figcraft's `ui-egui/src/present/media.rs`. The portable model is here: the
//! playback an action leaves on a layer, the video fills it reads, the seconds it trusts and the
//! fill lookup. The `Presenter` methods wait for the presenter's overlay and media state.

use std::collections::BTreeMap;

use figcraft_doc::color::{ImagePaint, PaintKind, Playhead};
use figcraft_doc::proto::MAX_VIDEO_SECS;
use figcraft_doc::{Document, NodeId};

/// A video layer's playback after an action changed it. `playhead` is `None` until an action
/// moves, plays or pauses the video, and `muted` until one mutes or unmutes it: until then each
/// video fill keeps its own options for that.
#[derive(Clone, Copy, Debug, Default)]
pub struct Media {
    /// Where the video is and whether it plays, once an action set it.
    pub playhead: Option<Playhead>,
    /// Whether it is muted, once an action set it.
    pub muted: Option<bool>,
}

/// Layer `id`'s first video fill, with its length and the seconds a frame shows.
pub fn video(doc: &Document, id: NodeId) -> Option<(&ImagePaint, f64, f64)> {
    videos(doc, id)
        .next()
        .map(|(_, img, total, frame)| (img, total, frame))
}

/// Layer `id`'s video fills, each with its place among the fills, its length and the seconds a
/// frame shows.
pub fn videos(doc: &Document, id: NodeId) -> impl Iterator<Item = (usize, &ImagePaint, f64, f64)> {
    doc.node(id)
        .into_iter()
        .flat_map(|n| n.fills.iter().enumerate())
        .filter_map(|(k, p)| match &p.kind {
            PaintKind::Image(img) => {
                figcraft_render::images::video_timing(&img.image, doc.images.get(&img.image))
                    .map(|(total, frame)| (k, img, total, frame))
            }
            _ => None,
        })
}

/// A seconds value from a file: finite and within a day.
pub fn secs(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, MAX_VIDEO_SECS)
    } else {
        0.0
    }
}

/// Video fill `img` of layer `id`: its playhead and whether it is muted, as an action left the
/// layer, else as the fill's own options start it.
pub fn media_of(media: &BTreeMap<NodeId, Media>, img: &ImagePaint, id: NodeId) -> (Playhead, bool) {
    let m = media.get(&id);
    let playhead = m.and_then(|m| m.playhead).unwrap_or(Playhead {
        offset: 0.0,
        playing: img.video.autoplay,
    });
    (playhead, m.and_then(|m| m.muted).unwrap_or(img.video.muted))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seconds_value_from_a_file_is_finite_and_within_a_day() {
        assert_eq!(secs(1.5), 1.5);
        assert_eq!(secs(-3.0), 0.0);
        assert_eq!(secs(MAX_VIDEO_SECS + 1.0), MAX_VIDEO_SECS);
        assert_eq!(secs(f64::NAN), 0.0);
        assert_eq!(secs(f64::INFINITY), 0.0);
    }

    #[test]
    fn a_layer_without_a_video_has_none() {
        let doc = Document::new("media");
        assert!(video(&doc, doc.pages[0]).is_none());
        assert_eq!(videos(&doc, doc.pages[0]).count(), 0);
        assert!(video(&doc, NodeId(9999)).is_none());
    }

    #[test]
    fn an_untouched_layer_starts_from_nothing() {
        let media: BTreeMap<NodeId, Media> = BTreeMap::new();
        assert_eq!(Media::default().playhead, None);
        assert_eq!(Media::default().muted, None);
        assert!(media.is_empty());
    }
}
