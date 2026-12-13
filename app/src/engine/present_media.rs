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
use figcraft_doc::proto::{Trigger, VideoOp, MAX_VIDEO_SECS};
use figcraft_doc::{Document, NodeId};
use serde_json::{json, Value};

use super::present::{OverlayState, Presenter};
use super::present_actions::Origin;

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

/// The playhead a video action leaves, from where the video is: `at` seconds in, whether it
/// plays, whether it ended, the seconds a skip takes, its length and the presenter's clock.
/// `None` for a mute, which leaves the playhead alone.
fn action_playhead(
    op: VideoOp,
    at: f64,
    playing: bool,
    ended: bool,
    n: f64,
    total: f64,
    t: f64,
) -> Option<Playhead> {
    let n = secs(n);
    let seek = |to: f64| to.clamp(0.0, total);
    let (pos, play) = match op {
        VideoOp::PlayPause => (at, !playing),
        VideoOp::Play => (at, true),
        // An ended video stays ended (Play starts it over), not held just before its end.
        VideoOp::Pause => (if ended { total } else { at }, false),
        VideoOp::SkipForward => (seek(at + n), playing),
        VideoOp::SkipBackward => (seek(at - n), playing),
        VideoOp::SkipTo => (seek(n), playing),
        VideoOp::MuteUnmute | VideoOp::Mute | VideoOp::Unmute => return None,
    };
    // Played again, a video that stopped at its end starts over; a skip goes where it says.
    let pos = if play && ended && matches!(op, VideoOp::Play | VideoOp::PlayPause) {
        0.0
    } else {
        pos
    };
    Some(Playhead {
        offset: if play { pos - t } else { pos },
        playing: play,
    })
}

/// The playheads the actions set, onto `doc`'s video fills (a layer only muted keeps each fill
/// playing by its own options).
pub fn apply_media(media: &BTreeMap<NodeId, Media>, doc: &mut Document) {
    for (id, playhead) in media
        .iter()
        .filter_map(|(id, media)| Some((id, media.playhead?)))
    {
        let Ok(node) = doc.get_mut(*id) else {
            continue;
        };
        for paint in &mut node.fills {
            if let PaintKind::Image(img) = &mut paint.kind {
                img.video.playhead = Some(playhead);
            }
        }
    }
}

impl Presenter {
    /// Seconds since layer `id` showed: since its overlay opened (the topmost overlay holding
    /// it; one animating out keeps its clock), else since the screen did. Videos and animated
    /// GIFs play on this clock. A display frame a little before the time asked for counts a
    /// frame due within a few milliseconds as due.
    pub fn media_clock(&self, doc: &Document, id: NodeId, now: f64) -> f64 {
        let holds = |overlay: &&OverlayState| doc.is_ancestor(overlay.id, id);
        let since = self
            .overlays
            .iter()
            .rev()
            .find(holds)
            .or_else(|| self.closing.iter().rev().map(|(_, o)| o).find(holds))
            .map_or(self.arrived, |overlay| overlay.opened);
        (now - since).max(0.0) + 0.005
    }

    /// The roots shown: the screen and its open overlays.
    pub fn media_roots(&self) -> Vec<NodeId> {
        std::iter::once(self.current())
            .chain(self.overlays.iter().map(|overlay| overlay.id))
            .collect()
    }

    /// How many times interaction `k` of `id`, a video trigger, has come round at `now`: its
    /// video ended, or reached its time (once at most when it doesn't loop). `None` for other
    /// triggers and layers without a video.
    pub fn media_count(&self, doc: &Document, id: NodeId, k: usize, now: f64) -> Option<u64> {
        let mark = match doc.node(id)?.interactions.get(k)?.trigger {
            Trigger::AfterVideoEnds => None,
            Trigger::VideoTime { secs: s } => Some(secs(s)),
            _ => return None,
        };
        let (img, total, _) = video(doc, id)?;
        let mark = mark.unwrap_or(total);
        let raw = media_of(&self.media, img, id)
            .0
            .time(self.media_clock(doc, id, now))
            .max(0.0);
        Some(match () {
            _ if raw < mark => 0,
            _ if !img.video.looping => 1,
            _ => ((raw - mark) / total).floor().min(1e9) as u64 + 1,
        })
    }

    /// Run video action `op` on layer `dest`'s video (`n`: the seconds a skip takes). False when
    /// it has no video.
    pub fn video_action(
        &mut self,
        doc: &Document,
        dest: NodeId,
        op: VideoOp,
        n: f64,
        now: f64,
    ) -> bool {
        let Some((img, total, _)) = video(doc, dest) else {
            return false;
        };
        let t = self.media_clock(doc, dest, now);
        let (playhead, muted) = media_of(&self.media, img, dest);
        let mut m = self.media.get(&dest).copied().unwrap_or_default();
        // It ran to its end and stopped there (it doesn't loop).
        let ended = !img.video.looping && playhead.time(t) >= total;
        let mut shown = img.clone();
        shown.video.playhead = Some(playhead);
        let Some((at, playing)) =
            figcraft_render::images::video_at(&shown, doc.images.get(&img.image), t)
        else {
            return false;
        };
        let at = at.rem_euclid(total);
        match action_playhead(op, at, playing, ended, n, total, t) {
            Some(playhead) => m.playhead = Some(playhead),
            None => {
                // A mute leaves the playhead alone.
                m.muted = Some(match op {
                    VideoOp::Mute => true,
                    VideoOp::Unmute => false,
                    _ => !muted,
                });
                self.media.insert(dest, m);
                return true;
            }
        }
        self.media.insert(dest, m);
        // Where the action took it counts as seen: a skip past a trigger's time doesn't fire it.
        if let Some(node) = doc.node(dest) {
            for k in 0..node.interactions.len() {
                if let Some(count) = self.media_count(doc, dest, k, now) {
                    self.media_seen.insert((dest, k), count);
                }
            }
        }
        self.rev += 1;
        true
    }

    /// Fire interaction `k` of `node` on the player; true when it changed what shows.
    pub fn fire(&mut self, node: NodeId, k: usize, now: f64) -> bool {
        self.player
            .borrow_mut()
            .fire(node, k, now, Origin::Timer)
            .changed()
    }

    /// Fire the video triggers in `root`'s subtree that came round since the last look. True
    /// when one changed what shows.
    pub fn fire_media(&mut self, doc: &Document, root: NodeId, now: f64) -> bool {
        let mut due = Vec::new();
        for id in doc.subtree(root) {
            let Some(node) = doc.node(id) else {
                continue;
            };
            for k in 0..node.interactions.len() {
                let Some(count) = self.media_count(doc, id, k, now) else {
                    continue;
                };
                // A count that went back (a skip) is where it counts from now.
                if count > self.media_seen.insert((id, k), count).unwrap_or(0) {
                    due.push((id, k));
                }
            }
        }
        let mut did = false;
        for (id, k) in due {
            did |= self.fire(id, k, now);
        }
        did
    }

    /// The video fills on the screen shown and its open overlays, for `ui.inspect`: the layer
    /// and the fill's place among its fills, where it is, whether it plays and whether it is
    /// muted (state only: no sound is played). Each fill plays by its own options until an action
    /// on its layer sets the layer's playback.
    pub fn media_json(&self) -> Value {
        let player = self.player.borrow();
        let Some(doc) = player.doc() else {
            return Value::Null;
        };
        let now = self.clock();
        let videos: Vec<Value> = self
            .media_roots()
            .into_iter()
            .flat_map(|root| doc.subtree(root))
            .flat_map(|id| {
                let t = self.media_clock(doc, id, now);
                videos(doc, id).filter_map(move |(k, img, ..)| {
                    let (playhead, muted) = media_of(&self.media, img, id);
                    let mut shown = img.clone();
                    shown.video.playhead = Some(playhead);
                    let (at, playing) =
                        figcraft_render::images::video_at(&shown, doc.images.get(&img.image), t)?;
                    Some(
                        json!({"id": id, "fill": k, "time": at, "playing": playing, "muted": muted, "sound": false}),
                    )
                })
            })
            .collect();
        json!(videos)
    }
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

    use std::rc::Rc;
    use std::sync::Arc;

    struct NoHost;

    impl crate::engine::present::Host for NoHost {
        fn exit(&self) {}
        fn open_link(&self, _url: &str) {}
    }

    #[test]
    fn an_overlay_restarts_the_clock_of_its_layers() {
        use figcraft_doc::NodeKind;

        let mut doc = Document::new("media");
        let page = doc.pages[0];
        let root = doc
            .create(page, NodeKind::Frame, "Overlay", 0.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        let child = doc
            .create(root, NodeKind::Rectangle, "Inside", 0.0, 0.0, 10.0, 10.0)
            .expect("a layer");
        let doc = Arc::new(doc);
        let mut presenter = Presenter::start(&doc, root, 10.0, Rc::new(NoHost));
        presenter.arrived = 10.0;
        assert!((presenter.media_clock(&doc, child, 13.0) - 3.005).abs() < 1e-9);
        presenter.overlays.push(OverlayState::new(root, 12.0, 0.2));
        assert!(
            (presenter.media_clock(&doc, child, 13.0) - 1.005).abs() < 1e-9,
            "the overlay's clock wins over the screen's"
        );
        presenter.overlays.clear();
        presenter
            .closing
            .push((12.5, OverlayState::new(root, 12.0, 0.2)));
        assert!(
            (presenter.media_clock(&doc, child, 13.0) - 1.005).abs() < 1e-9,
            "a closing overlay keeps its clock"
        );
    }

    #[test]
    fn an_action_on_a_layer_without_a_video_does_nothing() {
        let doc = Arc::new(Document::new("media"));
        let page = doc.pages[0];
        let mut presenter = Presenter::start(&doc, page, 0.0, Rc::new(NoHost));
        assert!(!presenter.video_action(&doc, page, VideoOp::Play, 0.0, 0.0));
        assert_eq!(presenter.media_count(&doc, page, 0, 0.0), None);
        assert_eq!(presenter.rev, 0, "nothing changed");
        assert!(presenter.media.is_empty());
    }

    #[test]
    fn the_roots_are_the_screen_and_its_open_overlays() {
        let mut doc = Document::new("media");
        let page = doc.pages[0];
        let overlay = doc.add_page("Overlay page");
        let doc = Arc::new(doc);
        let mut presenter = Presenter::start(&doc, page, 0.0, Rc::new(NoHost));
        assert_eq!(presenter.media_roots(), vec![page]);
        presenter
            .overlays
            .push(OverlayState::new(overlay, 0.0, 0.0));
        assert_eq!(presenter.media_roots(), vec![page, overlay]);
    }

    #[test]
    fn an_action_moves_the_playhead_the_way_the_video_is() {
        let head = |op, at, playing, ended| {
            action_playhead(op, at, playing, ended, 1.0, 10.0, 20.0).map(|p| (p.offset, p.playing))
        };
        // Play keeps the position and starts the clock from now.
        assert_eq!(head(VideoOp::Play, 3.0, false, false), Some((-17.0, true)));
        // Pause pins the position.
        assert_eq!(head(VideoOp::Pause, 3.0, true, false), Some((3.0, false)));
        // An ended video pauses at its end.
        assert_eq!(head(VideoOp::Pause, 9.5, true, true), Some((10.0, false)));
        // Played again from the end, it starts over.
        assert_eq!(head(VideoOp::Play, 9.5, false, true), Some((-20.0, true)));
        // Play/pause toggles.
        assert_eq!(
            head(VideoOp::PlayPause, 4.0, true, false),
            Some((4.0, false))
        );
        assert_eq!(
            head(VideoOp::PlayPause, 4.0, false, false),
            Some((-16.0, true))
        );
        // Skips stay within the clip, keep playing as it was and land on the time asked.
        assert_eq!(
            head(VideoOp::SkipForward, 9.5, true, false),
            Some((-10.0, true))
        );
        assert_eq!(
            head(VideoOp::SkipBackward, 0.5, false, false),
            Some((0.0, false))
        );
        assert_eq!(head(VideoOp::SkipTo, 1.0, true, false), Some((-19.0, true)));
        assert_eq!(
            head(VideoOp::SkipForward, 3.0, false, false),
            Some((4.0, false))
        );
        // A mute leaves the playhead alone.
        assert_eq!(head(VideoOp::Mute, 3.0, true, false), None);
    }

    #[test]
    fn a_playhead_is_applied_to_the_drawn_copy_only() {
        use figcraft_doc::color::{ImageScaleMode, Paint, Playhead};
        use figcraft_doc::{ImageData, NodeKind};

        let mut doc = Document::new("media");
        let page = doc.pages[0];
        let layer = doc
            .create(page, NodeKind::Rectangle, "Video", 0.0, 0.0, 10.0, 10.0)
            .expect("a layer");
        doc.images
            .insert("img".to_owned(), ImageData::new(Arc::new(Vec::new()), 1, 1));
        doc.get_mut(layer).expect("the layer").fills =
            vec![Paint::image("img", ImageScaleMode::Fill)];
        let playhead = Playhead {
            offset: 2.0,
            playing: true,
        };
        let media = BTreeMap::from([(
            layer,
            Media {
                playhead: Some(playhead),
                muted: Some(true),
            },
        )]);
        let mut shown = doc.clone();
        apply_media(&media, &mut shown);
        let fill = match &shown.node(layer).expect("the layer").fills[0].kind {
            PaintKind::Image(img) => img,
            _ => panic!("the fill is an image"),
        };
        assert_eq!(fill.video.playhead, Some(playhead));
        assert_eq!(
            media_of(&media, fill, layer),
            (playhead, true),
            "the action's mute is read too"
        );
        let source = match &doc.node(layer).expect("the layer").fills[0].kind {
            PaintKind::Image(img) => img,
            _ => panic!("the fill is an image"),
        };
        assert_eq!(
            source.video.playhead, None,
            "the source document keeps its own playback"
        );
    }

    #[test]
    fn a_document_without_videos_inspects_as_no_videos() {
        let doc = Arc::new(Document::new("media"));
        let page = doc.pages[0];
        let mut presenter = Presenter::start(&doc, page, 0.0, Rc::new(NoHost));
        assert_eq!(presenter.media_json(), json!([]));
        assert!(
            !presenter.fire_media(&doc, page, 0.0),
            "no video trigger comes round"
        );
    }
}
