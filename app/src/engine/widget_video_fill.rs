//! A video fill's play, scrub and time controls in the fill picker. They preview the video on the
//! canvas, one frame at a time through the video decoder, on a display copy of the document: the
//! document, its undo history and the file don't change, and the preview ends when the picker
//! closes or shows another paint.
//!
//! Ported from figcraft's `ui-egui/src/widgets/video_fill.rs`. The model is the reference's: the
//! preview's clock, the frame it shows and the display copy it hands the canvas. The controls are
//! a GPUI element and are not drawn yet.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::color::{PaintKind, Playhead};
use figcraft_doc::{Document, NodeId};
use gpui::{
    div, px, rgb, AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window,
};

use crate::theme;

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
        // A broken duration is a zero-length video: `clamp` panics on a NaN
        // bound and `rem_euclid(0.0)` is NaN, so neither may see the raw value.
        let total = if total.is_finite() && total > 0.0 {
            total
        } else {
            0.0
        };
        let at = if self.at.is_finite() {
            self.at.max(0.0)
        } else {
            0.0
        };
        let Some(since) = self.since else {
            return (at.clamp(0.0, total), false);
        };
        let raw = (at + (now - since).max(0.0)).max(0.0);
        match repeat {
            Repeat::Loop if total > 0.0 => (raw.rem_euclid(total), true),
            Repeat::Loop => (0.0, true),
            Repeat::Once if raw >= total => (total, false),
            Repeat::Once => (raw, true),
        }
    }
}

/// The middle of the frame showing `at` seconds into a video `total` seconds long whose frames
/// show `frame` seconds each: one time per frame, so a copy is made only when the frame changes.
pub fn frame_secs(at: f64, total: f64, frame: f64) -> f64 {
    if !frame.is_finite() || frame <= 0.0 || !total.is_finite() || total <= 0.0 {
        return 0.0;
    }
    let at = if at.is_finite() { at.max(0.0) } else { 0.0 };
    let last = ((total / frame).ceil() - 1.0).max(0.0);
    let i = (at / frame).floor().clamp(0.0, last);
    ((i + 0.5) * frame).min(total)
}

/// The shared preview a picker and the canvas hold.
pub type VideoPreviewHandle = Rc<RefCell<VideoPreview>>;

/// What the canvas draws for `base` while a video preview shows a frame other than the still
/// one.
pub fn canvas_doc(preview: &VideoPreview, base: &Arc<Document>) -> Option<Arc<Document>> {
    let (made_from, secs, shown) = preview.shown.as_ref()?;
    // An edit since the picker last drew: the same frame, on the edited document.
    Some(if Arc::ptr_eq(made_from, base) {
        shown.clone()
    } else {
        display(base, preview, *secs)
    })
}

/// Motion's page evaluated at its playhead (`motion`) with the video preview's frame on it, when
/// the preview shows a frame other than the still one; else `motion` as it is.
pub fn over_motion(preview: &mut VideoPreview, motion: Arc<Document>) -> Arc<Document> {
    let Some(secs) = preview.shown.as_ref().map(|shown| shown.1) else {
        preview.over_motion = None;
        return motion;
    };
    if let Some((from, at, doc)) = &preview.over_motion {
        if Arc::ptr_eq(from, &motion) && *at == secs {
            return doc.clone();
        }
    }
    let doc = display(&motion, preview, secs);
    preview.over_motion = Some((motion, secs, doc.clone()));
    doc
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

/// The clock and the video's timing, as the controls read them.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// The UI clock, in seconds.
    pub now: f64,
    /// The video's length, in seconds.
    pub total: f64,
    /// How long one frame shows, in seconds.
    pub frame: f64,
    /// Whether it starts over at its end.
    pub repeat: Repeat,
}

/// How many segments the scrub rail has.
const SEGMENTS: usize = 20;

/// The video fill's controls: play/pause, a scrub rail and the time readout.
///
/// The scrub is a segmented rail rather than egui's continuous slider: GPUI has
/// no slider widget yet, and a segment's click is its time. A click runs in the
/// frame it was drawn in, so it uses that frame's clock.
pub fn video_fill_controls<T: 'static>(
    preview: &VideoPreviewHandle,
    timing: Timing,
    base: Option<&Arc<Document>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let now = timing.now;
    let (at, playing) = {
        let mut p = preview.borrow_mut();
        p.seen = true;
        let (at, playing) = p.time(now, timing.total, timing.repeat);
        if p.since.is_some() && !playing {
            // It ran to its end and stops there.
            (p.at, p.since) = (at, None);
        }
        // The canvas shows the still first frame until the preview moves off it.
        let moved = playing || at > 0.0;
        p.shown = match base {
            Some(base) if moved => {
                let secs = frame_secs(at, timing.total, timing.frame);
                match p.shown.take() {
                    Some(s) if Arc::ptr_eq(&s.0, base) && s.1 == secs => Some(s),
                    _ => Some((base.clone(), secs, display(base, &p, secs))),
                }
            }
            _ => None,
        };
        (at, playing)
    };

    let play = {
        let preview = Rc::clone(preview);
        let (total, frame, repeat) = (timing.total, timing.frame, timing.repeat);
        move |_: &mut T, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<T>| {
            let mut p = preview.borrow_mut();
            let (at, playing) = p.time(now, total, repeat);
            if playing {
                (p.at, p.since) = (at, None);
            } else {
                // Played again from its end, it starts over.
                p.at = if at >= total - frame / 2.0 { 0.0 } else { at };
                p.since = Some(now);
            }
            cx.notify();
        }
    };

    let precision = if timing.total < TENTHS_BELOW {
        Precision::Tenths
    } else {
        Precision::Seconds
    };
    let readout = format!(
        "{} / {}",
        clock_text(at, precision),
        clock_text(timing.total, precision)
    );
    let filled = if timing.total > 0.0 {
        ((at / timing.total) * SEGMENTS as f64).round() as usize
    } else {
        0
    };
    let mut rail = div()
        .id("video-fill-scrub")
        .debug_selector(|| "video-fill-scrub".to_owned())
        .flex()
        .flex_1()
        .items_center()
        .gap(px(1.0));
    for i in 0..=SEGMENTS {
        let preview = Rc::clone(preview);
        let value = timing.total * i as f64 / SEGMENTS as f64;
        rail = rail.child(
            div()
                .id(SharedString::from(format!("video-fill-scrub-{i}")))
                .debug_selector(move || format!("video-fill-scrub-{i}"))
                .flex_1()
                .h(px(6.0))
                .rounded_full()
                .bg(rgb(if i <= filled {
                    theme::tokens_now().accent
                } else {
                    theme::tokens_now().border
                }))
                .cursor_pointer()
                .on_click(cx.listener(move |_: &mut T, _, _, cx| {
                    let mut p = preview.borrow_mut();
                    let playing = p.since.is_some();
                    p.at = value;
                    p.since = playing.then_some(now);
                    cx.notify();
                })),
        );
    }

    div()
        .id("video-fill-controls")
        .debug_selector(|| "video-fill-controls".to_owned())
        .flex()
        .items_center()
        .gap_2()
        .h(px(24.0))
        .child(
            div()
                .id("video-fill-play")
                .debug_selector(|| "video-fill-play".to_owned())
                .cursor_pointer()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text))
                .child(if playing { "⏸" } else { "▶" })
                .on_click(cx.listener(play)),
        )
        .child(rail)
        .child(
            div()
                .id("video-fill-readout")
                .debug_selector(|| "video-fill-readout".to_owned())
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_secondary))
                .child(readout),
        )
        .into_any_element()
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
    fn a_broken_duration_is_a_zero_length_video_not_a_panic() {
        // `clamp` panics on a NaN bound, and `rem_euclid(0.0)` is NaN.
        assert_eq!(
            preview(2.0, None).time(50.0, f64::NAN, Repeat::Once),
            (0.0, false)
        );
        assert_eq!(
            preview(2.0, Some(1.0)).time(50.0, f64::NAN, Repeat::Once),
            (0.0, false)
        );
        assert_eq!(
            preview(9.0, Some(0.0)).time(4.0, 0.0, Repeat::Loop),
            (0.0, true),
            "a zero-length loop has no span to wrap in"
        );
        assert_eq!(
            preview(f64::NAN, None).time(50.0, 10.0, Repeat::Once),
            (0.0, false)
        );
        assert_eq!(frame_secs(1.0, 10.0, 0.0), 0.0, "no frame duration");
        assert_eq!(frame_secs(f64::NAN, 10.0, 0.5), 0.25);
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

    #[test]
    fn the_canvas_draws_the_shown_copy_made_from_the_same_document() {
        let base = Arc::new(Document::new("base"));
        let shown = Arc::new(Document::new("shown"));
        let mut p = VideoPreview::new(&[], Paints::Fills, 0, "video");
        p.shown = Some((Arc::clone(&base), 1.0, Arc::clone(&shown)));
        assert!(Arc::ptr_eq(&canvas_doc(&p, &base).expect("a copy"), &shown));
        let edited = Arc::new(Document::new("edited"));
        assert!(
            !Arc::ptr_eq(&canvas_doc(&p, &edited).expect("a copy"), &shown),
            "an edited document gets the frame put on it again"
        );
        p.shown = None;
        assert!(canvas_doc(&p, &base).is_none());
    }

    #[test]
    fn motion_keeps_its_copy_until_the_frame_changes() {
        let motion = Arc::new(Document::new("motion"));
        let mut p = VideoPreview::new(&[], Paints::Fills, 0, "video");
        assert!(
            Arc::ptr_eq(&over_motion(&mut p, Arc::clone(&motion)), &motion),
            "nothing shown, nothing changes"
        );
        let shown = Arc::new(Document::new("shown"));
        p.shown = Some((Arc::new(Document::new("base")), 1.0, shown));
        let first = over_motion(&mut p, Arc::clone(&motion));
        let second = over_motion(&mut p, Arc::clone(&motion));
        assert!(
            Arc::ptr_eq(&first, &second),
            "the same frame hands back the same copy"
        );
    }

    // ── The controls, in a real window ───────────────────────────────────────

    use gpui::{point, size, Entity, Modifiers, Render, VisualTestContext};

    /// A surface drawing the controls over a preview.
    struct ControlsHost {
        preview: VideoPreviewHandle,
        timing: Timing,
    }

    impl Render for ControlsHost {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            video_fill_controls(&self.preview, self.timing, None, cx)
        }
    }

    /// Draw the controls and settle.
    fn draw(root: &Entity<ControlsHost>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(400.0), px(200.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// Click an element the controls draw.
    fn click(window: &mut VisualTestContext, selector: &'static str) {
        let bounds = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the controls draw {selector}"));
        window.simulate_click(bounds.center(), Modifiers::none());
        window.run_until_parked();
    }

    #[gpui::test]
    fn play_starts_the_clock_and_a_segment_scrubs(cx: &mut gpui::TestAppContext) {
        let preview = Rc::new(RefCell::new(VideoPreview::new(
            &[],
            Paints::Fills,
            0,
            "video",
        )));
        let timing = Timing {
            now: 100.0,
            total: 10.0,
            frame: 0.5,
            repeat: Repeat::Once,
        };
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| ControlsHost {
            preview: Rc::clone(&preview),
            timing,
        });
        draw(&root, window);
        click(window, "video-fill-play");
        assert_eq!(preview.borrow().since, Some(100.0), "play starts the clock");
        click(window, "video-fill-scrub-10");
        assert_eq!(preview.borrow().at, 5.0, "the tenth segment is half way");
        assert!(
            preview.borrow().since.is_some(),
            "a scrub while playing keeps playing"
        );
    }

    #[gpui::test]
    fn a_paused_scrub_stays_paused(cx: &mut gpui::TestAppContext) {
        let preview = Rc::new(RefCell::new(VideoPreview::new(
            &[],
            Paints::Fills,
            0,
            "video",
        )));
        let timing = Timing {
            now: 100.0,
            total: 10.0,
            frame: 0.5,
            repeat: Repeat::Once,
        };
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| ControlsHost {
            preview: Rc::clone(&preview),
            timing,
        });
        draw(&root, window);
        click(window, "video-fill-scrub-5");
        assert_eq!(preview.borrow().at, 2.5);
        assert_eq!(preview.borrow().since, None, "a paused scrub stays paused");
    }
}
