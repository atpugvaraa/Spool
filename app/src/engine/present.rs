//! Present mode: the presenter that runs a prototype in the window.
//!
//! Ported from figcraft's `ui-egui/src/present.rs`: the presentation's model
//! (whether one is open, the player it runs, its options, its side panels, the
//! link notice and what Escape closes first) and the minimal window that
//! mounts the pieces ported so far: [`PresentPlayerLayer`] for the screen,
//! [`PresentBars`] for the chrome and [`PresentLayout`] for the geometry.
//!
//! # What is here
//!
//! - [`Presenter::start`] opens a presentation on a frame, running a
//!   [`PresentPlayer`] on its own copy of the document;
//! - [`Presenter::sync`] follows the editor's document into the player and
//!   [`Presenter::relayout`] lays the player's copy out again;
//! - [`Presenter::key`] and [`Presenter::chrome`] run what the viewer does: a
//!   key press goes to the player, a bar or navigation control changes the
//!   presentation (restart, the frame steps, the device, the scale, comments,
//!   Inspect, hide UI, a menu, close);
//! - [`Presenter::escape`] closes one thing: the link notice, then an open
//!   menu, then the comment mode, then the presentation itself;
//! - [`present_element`] composes the window: [`PresentPlayerLayer`] (the
//!   prototype on its device, the picture, the bars) with the presenter's
//!   options, pan and input.
//!
//! # What is not here
//!
//! The preview pane, presentations in OS windows, the comments and Inspect
//! panels' contents, overlays, transitions, media, widgets and pointer input.
//! [`Host`] is what the shell provides for the two things a presentation must
//! ask it to do: close, and open a link.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::proto::{Easing, OverlayAnchor, OverlayPosition, PrototypeSettings, Transition};
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_geom::{Point, Rect, Vec2};
use gpui::{
    div, px, rgb, rgba, AnyElement, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled,
};
use gpui::{FocusHandle, RenderImage};

use crate::theme;

use super::present_chrome::{
    BarAction, BarState, ChromeAction, DeviceChoice, NavAction, NavMenu, Position,
};
use super::present_detail::{Answer, Ask, Asked, DetailWorker};
use super::present_layout::{OverlayPlacement, Place, PresentScale, PresentView};
use super::present_media::Media;
use super::present_player::{OverlayAction, PresentPlayer, PresentPlayerLayer};

/// Where a drag-started transition follows the pointer: where the drag began,
/// the unit vector it moves along, and the distance that completes it, in
/// screen points.
pub type Follow = ((f32, f32), (f32, f32), f32);

// ---------------------------------------------------------------------------
// The host
// ---------------------------------------------------------------------------

/// What the presentation asks the shell to do.
///
/// The methods take `&self` because the presenter shares its host behind an
/// [`Rc`] with the callbacks it mounts; an implementation with state reaches
/// it through its own interior mutability (a GPUI entity handle, a channel).
///
/// Neither method may call back into the presenter that called it: a
/// presentation closes by telling the host, and the host unmounts it after.
pub trait Host {
    /// Close the presentation: the shell drops it from the window.
    fn exit(&self);
    /// Open a link the prototype asked for.
    fn open_link(&self, url: &str);
}

// ---------------------------------------------------------------------------
// The options
// ---------------------------------------------------------------------------

/// The presenter's options (the full-window part of figcraft's `PresentView`,
/// less the scale and device frame the layout already takes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// How the prototype is sized in the window.
    pub scale: PresentScale,
    /// Draw the device's body around its screen.
    pub device_frame: bool,
    /// Comment mode: pins on the presented frame, a click there places a
    /// comment, and the comments sidebar lists the threads.
    pub comments: bool,
    /// A click where nothing reacts flashes the hotspots.
    pub hotspot_hints: bool,
    /// Hide UI: the bars above and under the prototype are gone, so the
    /// prototype shows alone.
    pub hide_ui: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            scale: PresentScale::Fit,
            device_frame: true,
            comments: false,
            hotspot_hints: true,
            hide_ui: false,
        }
    }
}

/// Which side panels are open beside the prototype.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Panels {
    /// The comments sidebar.
    pub comments: bool,
    /// The Inspect panel.
    pub inspect: bool,
}

// ---------------------------------------------------------------------------
// The link notice
// ---------------------------------------------------------------------------

/// Where a link opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    SameTab,
    NewTab,
}

/// A link the prototype opened, waiting for the viewer to open or dismiss it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkNotice {
    pub url: String,
    pub target: LinkTarget,
    /// "Don't show this again" is ticked; `None` when the notice does not
    /// offer it (the viewer did not fire the link, so skipping would not cover
    /// it, or they skip it already).
    pub skip: Option<bool>,
}

// ---------------------------------------------------------------------------
// Escape
// ---------------------------------------------------------------------------

/// What Escape closes first while presenting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Escape {
    /// The link notice waiting for the viewer.
    LinkNotice,
    /// A navigation bar menu.
    Menu,
    /// The comment mode.
    CommentMode,
    /// Nothing else is open: the presentation closes.
    Presentation,
}

// ---------------------------------------------------------------------------
// The presenter
// ---------------------------------------------------------------------------

/// A running screen transition.
///
/// The subset the media and drawing units schedule on: the documents and frames
/// it moves between, its clock and easing, and whether a frame has been drawn
/// (a Smart Animate's clock starts once its first frame is ready). The texture
/// it draws is the painter's.
pub struct Anim {
    /// The document the transition comes from.
    pub from_doc: Document,
    /// The frame it comes from.
    pub from_frame: NodeId,
    /// The transition between the two frames.
    pub transition: Transition,
    /// When it started, on the UI clock.
    pub start: f64,
    /// How long it takes.
    pub dur: f64,
    /// Its easing.
    pub easing: Easing,
    /// Started by a drag: while the pointer stays down the transition follows it
    /// (where the drag began, the unit vector it moves along and the distance that
    /// completes it, in screen points).
    pub follow: Option<Follow>,
    /// A frame of it has been drawn.
    pub shown: bool,
}

impl Anim {
    /// Linear progress at `now`, clamped: 0 at the start, 1 at the end.
    pub fn progress(&self, now: f64) -> f32 {
        ((now - self.start) / self.dur.max(1e-3)).clamp(0.0, 1.0) as f32
    }

    /// Whether it has finished at `now`.
    pub fn finished(&self, now: f64) -> bool {
        self.progress(now) >= 1.0
    }

    /// Eased progress at `now`, through the ported present easing.
    pub fn eased(&self, now: f64) -> f32 {
        super::present_transition::eased(self.easing, self.progress(now))
    }
}

/// What a wheel or drag scrolls: a frame with overflow (offsets in page units),
/// or the whole view when the prototype is bigger than the window (offsets in
/// screen points).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scroller {
    /// A frame's contents.
    Frame(NodeId),
    /// The whole view.
    View,
}

/// Scrolling that keeps going after the wheel or the pointer let go, slowing
/// down; past the end of the range (only after a drag, `bounce`) it springs back.
#[derive(Clone, Copy, Debug)]
pub struct Fling {
    /// What scrolls.
    pub target: Scroller,
    /// Units per second.
    pub vel: (f64, f64),
    /// How quickly it slows down (1/s).
    pub decay: f64,
    /// Whether it bounces back past the end.
    pub bounce: bool,
    /// When it last moved (UI clock, seconds).
    pub at: f64,
}

/// One overlay open over the presented frame.
#[derive(Clone, Debug)]
pub struct OverlayState {
    /// The overlay's layer.
    pub id: NodeId,
    /// Where on the screen it sits.
    pub position: OverlayPosition,
    /// A click outside it closes it.
    pub close_on_outside: bool,
    /// The layer that opened it, in page units of the presented frame (so it
    /// follows the frame when the window resizes or the view pans).
    pub anchor: Option<Rect>,
    /// Manual position: the overlay's top-left from the anchor's (page units).
    pub offset: Option<Vec2>,
    /// What it anchors to: the screen, or the layer that opened it.
    pub anchor_to: OverlayAnchor,
    /// The UI clock when it opened.
    pub opened: f64,
    /// How long its opening transition takes.
    pub dur: f64,
    /// The transition it opens with.
    pub transition: Transition,
    /// Its easing.
    pub easing: Easing,
    /// The colour drawn behind it, when it has one.
    pub background: Option<figcraft_doc::color::Color>,
}

impl OverlayState {
    /// An overlay of `id` opened at `opened`, its transition lasting `dur`.
    pub fn new(id: NodeId, opened: f64, dur: f64) -> Self {
        Self {
            id,
            position: OverlayPosition::Center,
            close_on_outside: true,
            anchor: None,
            offset: None,
            anchor_to: OverlayAnchor::Screen,
            opened,
            dur,
            transition: Transition::Dissolve,
            easing: Easing::Linear,
            background: None,
        }
    }

    /// The progress it shows at `now`: 1 when it has no duration.
    pub fn progress(&self, now: f64) -> f64 {
        if self.dur > 0.0 {
            ((now - self.opened) / self.dur).clamp(0.0, 1.0)
        } else {
            1.0
        }
    }

    /// The progress it shows while closing, from when it started closing `at`.
    pub fn closing_progress(&self, at: f64, now: f64) -> f64 {
        1.0 - ((now - at) / self.dur.max(1e-3)).clamp(0.0, 1.0)
    }

    /// Where it draws at `raw` progress: its transition eased by its own easing. An
    /// instant overlay is the end of a dissolve.
    pub fn placement_at(&self, raw: f64) -> super::present_transition::FramePlacement {
        let eased = super::present_transition::eased(self.easing, raw as f32);
        if matches!(self.transition, Transition::Instant) {
            super::present_transition::transition_frames(Transition::Dissolve, 1.0)
        } else {
            super::present_transition::transition_frames(self.transition, eased)
        }
    }

    /// Where it draws at `now`: its transition eased by its own easing. An instant
    /// overlay is the end of a dissolve.
    pub fn placement(&self, now: f64) -> super::present_transition::FramePlacement {
        self.placement_at(self.progress(now))
    }
}

impl From<&OverlayState> for OverlayPlacement {
    fn from(overlay: &OverlayState) -> Self {
        Self {
            id: overlay.id,
            position: overlay.position,
            anchor_to: overlay.anchor_to,
            anchor: overlay.anchor,
            offset: overlay.offset,
        }
    }
}

/// A rendered detail: the page area it covers, its texture and the key it was made for.
#[derive(Clone)]
pub struct DetailTex {
    /// The page area it covers.
    pub bounds: Rect,
    /// The rendered image.
    pub image: Arc<RenderImage>,
    /// The presenter revision, pixel scale and animation clock it was made for.
    pub key: (u64, u64, u64),
}

/// The presentation running in a window: its player, its options and what is
/// open around it.
///
/// The model is plain state; [`present_element`] mounts it by sharing it
/// (`Rc<RefCell<Presenter>>`) with the callbacks the window runs.
pub struct Presenter {
    open: bool,
    pub(crate) player: Rc<RefCell<PresentPlayer>>,
    host: Rc<dyn Host>,
    /// The page's prototype settings as the presentation shows them: the
    /// device, rotation, colour and responsive flag. Device choices change
    /// this copy, not the file.
    settings: PrototypeSettings,
    /// The flow's frames: the top-level frames of the presented frame's page,
    /// in reading order (the reachable-flow walk is a later slice).
    frames: Vec<NodeId>,
    options: Options,
    panels: Panels,
    /// The navigation bar's open menu.
    menu: Option<NavMenu>,
    /// The link waiting for the viewer.
    link_notice: Option<LinkNotice>,
    /// How far the view is panned into what overflows the window.
    pan: Vec2,
    /// The time of the last frame, for the callbacks the window runs.
    clock: f64,
    /// Video playback the actions set, per layer.
    pub(crate) media: BTreeMap<NodeId, Media>,
    /// How many times each video trigger had come round when last looked.
    pub(crate) media_seen: BTreeMap<(NodeId, usize), u64>,
    /// The screen transition playing, if one is.
    pub(crate) anim: Option<Anim>,
    /// The animation's texture, once a frame has been rendered.
    #[allow(
        dead_code,
        reason = "kept alive for the animation's lifetime; dropping it frees the texture"
    )]
    pub(crate) anim_tex: Option<Arc<RenderImage>>,
    /// The resolution fraction the last smart-animate frame was rendered at.
    pub(crate) anim_detail: f64,
    /// How long the last smart-animate frame took, in milliseconds.
    pub(crate) render_ms: f64,
    /// The last detail view asked for: its visible page area and pixel scale.
    pub(crate) last_view: Option<(Rect, f64)>,
    /// The worker rendering the sharp detail of the view.
    pub(crate) detail_worker: Option<DetailWorker>,
    /// The detail asked for last.
    pub(crate) detail_asked: Option<Asked>,
    /// The detail texture in hand: the layer it is of and the picture.
    pub(crate) detail: Option<(NodeId, DetailTex)>,
    /// When the hotspot flash ends, on the UI clock.
    pub(crate) flash_until: f64,
    /// The scroll a drag is moving: what, and the offset it started from.
    pub(crate) drag_scroll: Option<(Scroller, (f64, f64))>,
    /// The scroll still running after the pointer let go.
    pub(crate) fling: Option<Fling>,
    /// The wheel's scroll for this frame.
    pub(crate) wheel: Option<(Scroller, (f64, f64))>,
    /// The overlays open over the frame, in opening order.
    pub(crate) overlays: Vec<OverlayState>,
    /// Overlays animating out: when they started and their state.
    pub(crate) closing: Vec<(f64, OverlayState)>,
    /// The layer under the pointer, shown by the Inspect panel.
    pub(crate) inspected: Option<NodeId>,
    /// When the presented frame arrived on screen.
    pub(crate) arrived: f64,
    /// A revision, bumped when an action changes what shows.
    pub(crate) rev: u64,
}

impl Presenter {
    /// Open a presentation on `frame` of `doc`, running a player from `now`.
    pub fn start(doc: &Arc<Document>, frame: NodeId, now: f64, host: Rc<dyn Host>) -> Self {
        let mut presenter = Self {
            open: true,
            player: Rc::new(RefCell::new(PresentPlayer::new(doc, frame, now))),
            host,
            settings: PrototypeSettings::default(),
            frames: Vec::new(),
            options: Options::default(),
            panels: Panels::default(),
            menu: None,
            link_notice: None,
            pan: Vec2::ZERO,
            clock: now,
            media: BTreeMap::new(),
            media_seen: BTreeMap::new(),
            anim: None,
            anim_tex: None,
            anim_detail: 1.0,
            render_ms: 0.0,
            last_view: None,
            detail_worker: None,
            detail_asked: None,
            detail: None,
            flash_until: 0.0,
            drag_scroll: None,
            fling: None,
            wheel: None,
            overlays: Vec::new(),
            closing: Vec::new(),
            inspected: None,
            arrived: now,
            rev: 0,
        };
        presenter.player.borrow_mut().view.hotspot_hints = presenter.options.hotspot_hints;
        presenter.refresh();
        presenter
    }

    /// The presenter as the window shares it.
    pub fn shared(self) -> Rc<RefCell<Self>> {
        Rc::new(RefCell::new(self))
    }

    /// Whether a presentation is open.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The frame on screen.
    pub fn current(&self) -> NodeId {
        self.player.borrow().current
    }

    /// The flow's frames, the presented one included.
    pub fn frames(&self) -> &[NodeId] {
        &self.frames
    }

    /// The presenter's options.
    pub fn options(&self) -> Options {
        self.options
    }

    /// Which side panels are open.
    pub fn panels(&self) -> Panels {
        self.panels
    }

    /// The link waiting for the viewer, if one is.
    pub fn link_notice(&self) -> Option<&LinkNotice> {
        self.link_notice.as_ref()
    }

    /// The open navigation menu, if one is.
    pub fn menu(&self) -> Option<NavMenu> {
        self.menu
    }

    /// How far the view is panned into what overflows the window.
    pub fn pan(&self) -> Vec2 {
        self.pan
    }

    /// The layout options: the scale and whether the device frame is drawn.
    pub fn view(&self) -> PresentView {
        PresentView {
            scale: self.options.scale,
            device_frame: self.options.device_frame,
        }
    }

    /// The time of the last frame.
    pub fn clock(&self) -> f64 {
        self.clock
    }

    /// Move the clock to `now` (the window calls this each frame), running the video
    /// triggers that came round on the screen and its overlays. Whether anything changed.
    pub fn tick(&mut self, now: f64) -> bool {
        self.clock = now;
        if !self.open || self.anim.is_some() {
            return false;
        }
        let Some(doc) = self.player.borrow().doc().cloned() else {
            return false;
        };
        let mut changed = false;
        for root in self.media_roots() {
            if self.fire_media(&doc, root, now) {
                changed = true;
                break;
            }
        }
        self.run_videos(now);
        self.run_overlays(now);
        if changed {
            self.refresh();
        }
        changed
    }

    /// Whether the hotspot flash (after a click on nothing) still shows at `now`.
    pub fn flashing(&self, now: f64) -> bool {
        now < self.flash_until
    }

    /// The overlays to draw at `now`, closing ones first, with their progress.
    pub fn overlays_at(&self, now: f64) -> Vec<(f64, OverlayState)> {
        let mut overlays: Vec<(f64, OverlayState)> = self
            .overlays
            .iter()
            .map(|overlay| (overlay.progress(now), overlay.clone()))
            .collect();
        for (at, overlay) in &self.closing {
            if now - at >= overlay.dur {
                continue;
            }
            overlays.insert(0, (overlay.closing_progress(*at, now), overlay.clone()));
        }
        overlays
    }

    /// Close the top overlay: whether one was open. One closed mid-opening
    /// reverses from where it got to; an instant one just goes.
    pub fn close_overlay(&mut self, now: f64) -> bool {
        let Some(overlay) = self.overlays.pop() else {
            return false;
        };
        if !matches!(overlay.transition, Transition::Instant) && overlay.dur > 0.0 {
            let shown = ((now - overlay.opened) / overlay.dur).clamp(0.0, 1.0);
            self.closing
                .push((now - (1.0 - shown) * overlay.dur, overlay));
        }
        true
    }

    /// Drop the closing animations that have finished at `now`. They are kept
    /// until after the frame that ends them is drawn, so they stay paired with
    /// the layout.
    pub fn prune_closing(&mut self, now: f64) {
        self.closing.retain(|(at, overlay)| now - at < overlay.dur);
    }

    /// Open `overlay` over the presented frame: whether the document still has its
    /// layer. Its video starts over. (The vendor also drops delays aimed at the
    /// layer; the delay queue is not ported.)
    pub fn open_overlay(&mut self, doc: &Document, overlay: OverlayState) -> bool {
        if !doc.contains(overlay.id) {
            return false;
        }
        self.reset_media_in(doc, overlay.id);
        self.overlays.push(overlay);
        true
    }

    /// Swap the top overlay's layer for `dest` (opening one when none is), its
    /// transition restarting at `now`: whether the document has `dest`.
    pub fn swap_overlay(
        &mut self,
        doc: &Document,
        dest: NodeId,
        now: f64,
        transition: Transition,
        dur: f64,
        easing: Easing,
    ) -> bool {
        if !doc.contains(dest) {
            return false;
        }
        self.reset_media_in(doc, dest);
        match self.overlays.last_mut() {
            Some(overlay) => {
                overlay.id = dest;
                overlay.opened = now;
                overlay.transition = transition;
                overlay.dur = dur;
                overlay.easing = easing;
            }
            None => {
                let mut overlay = OverlayState::new(dest, now, dur);
                overlay.transition = transition;
                overlay.easing = easing;
                self.overlays.push(overlay);
            }
        }
        true
    }

    /// The detail view changed since the last frame: its visible page area or pixel scale
    /// moved. Records the new one.
    pub fn detail_view_changed(&mut self, visible: Rect, px: f64) -> bool {
        self.last_view
            .replace((visible, px))
            .is_some_and(|(view, scale)| {
                !super::present_draw::same_view(view, visible) || scale != px
            })
    }

    /// Whether the detail is moving: the view changed, or a fling, drag scroll or wheel runs.
    /// The detail is rendered once it is still.
    pub fn detail_moving(&mut self, visible: Rect, px: f64) -> bool {
        let changed = self.detail_view_changed(visible, px);
        changed || self.fling.is_some() || self.drag_scroll.is_some() || self.wheel.is_some()
    }

    /// The part of the frame in view at the full pixel scale `px`, when the whole frame's
    /// texture is capped below it: asked of a worker once the view is still, and the last
    /// detail while it covers the view. `whole` is the frame's page bounds, `visible` what is
    /// in view and `side` the GPU's texture limit.
    #[expect(
        clippy::too_many_arguments,
        reason = "the texture request has independent dimensions"
    )]
    pub fn detail_texture(
        &mut self,
        doc: &Document,
        id: NodeId,
        px: f64,
        whole: Rect,
        visible: Rect,
        moving: bool,
        now: f64,
        side: f64,
    ) -> Option<DetailTex> {
        // Converted back from the screen, the view can stand a rounding error outside the
        // frame, which a detail (always inside it) never covers: a still view would then
        // render a new detail every frame.
        let visible = visible.intersect(whole);
        let fonts = figcraft_text::layout_generation();
        let key = (self.rev, px.to_bits(), fonts);
        let covers = |b: &Rect| {
            b.x0 <= visible.x0 && b.y0 <= visible.y0 && b.x1 >= visible.x1 && b.y1 >= visible.y1
        };
        self.take_detail();
        let asked = self
            .detail_asked
            .is_some_and(|a| a.id == id && a.key == key && a.fonts == fonts && covers(&a.bounds));
        // A detail of this view still rendering is waited for, not replaced.
        let rendering = self.detail_asked.is_some_and(|a| {
            a.id == id
                && a.key.0 == key.0
                && a.key.1 == key.1
                && a.fonts == fonts
                && covers(&a.bounds)
                && self
                    .detail_worker
                    .as_ref()
                    .is_some_and(|worker| worker.waiting(a.seq))
        });
        let rect = super::present_actions::detail_plan(whole, visible, px, side)?;
        if !moving && !asked && !rendering {
            let ask = Ask {
                doc: doc.clone(),
                id,
                rect,
                scale: super::present_actions::texture_scale_for(rect, px, side),
                live: figcraft_render::Live {
                    time: now,
                    pointer: None,
                },
            };
            let seq = self
                .detail_worker
                .get_or_insert_with(|| DetailWorker::new(|| {}))
                .submit(ask);
            self.detail_asked = Some(Asked {
                seq,
                id,
                key,
                bounds: rect,
                fonts,
            });
            self.take_detail();
        }
        self.detail
            .as_ref()
            .filter(|(did, detail)| *did == id && detail.key.1 == key.1 && covers(&detail.bounds))
            .map(|(_, detail)| detail.clone())
    }

    /// The worker's answer to the last detail asked, as the detail.
    fn take_detail(&mut self) {
        if let Some(answer) = self.detail_worker.as_mut().and_then(DetailWorker::poll) {
            self.use_detail(answer);
        }
    }

    /// The answer `answer` as the detail, when it is the one asked for.
    fn use_detail(&mut self, answer: Answer) {
        let Some(Asked {
            seq,
            id,
            key,
            bounds,
            ..
        }) = self.detail_asked
        else {
            return;
        };
        if answer.seq != seq {
            return;
        }
        self.detail = answer
            .image
            .map(|image| (id, DetailTex { bounds, image, key }));
    }

    /// Wait for the detail asked last and take it (tests: the worker renders on its own thread).
    #[cfg(test)]
    pub fn settle_detail(&mut self) {
        if let Some(answer) = self.detail_worker.as_mut().and_then(DetailWorker::wait) {
            self.use_detail(answer);
        }
    }

    /// Note how long a smart-animate frame took: lower the next frame's resolution to
    /// fit the budget, and start the transition's clock once its first frame is ready.
    ///
    /// The first frame's time (with the work of the click that started it) would
    /// otherwise be cut from the start of the motion, where a spring moves fastest.
    pub fn note_anim_frame(&mut self, now: f64, ms: Option<f64>) {
        if let Some(ms) = ms {
            self.render_ms = ms;
            self.anim_detail = super::present_draw::next_anim_detail(self.anim_detail, ms);
        }
        if let Some(anim) = self.anim.as_mut() {
            if !anim.shown {
                anim.shown = true;
                if anim.follow.is_none() {
                    if let Some(ms) = ms {
                        anim.start = now + ms / 1000.0;
                    }
                }
            }
        }
    }

    /// An overlay `root` opens (or opens again): its videos start over on its clock.
    pub fn reset_media_in(&mut self, doc: &Document, root: NodeId) {
        self.media.retain(|id, _| !doc.is_ancestor(root, *id));
        self.media_seen
            .retain(|(id, _), _| !doc.is_ancestor(root, *id));
    }

    /// The playheads the actions set, onto the display copy's video fills (a layer only muted
    /// keeps each fill playing by its own options).
    pub fn apply_media(&self, doc: &mut Document) {
        super::present_media::apply_media(&self.media, doc);
    }

    /// Follow the editor's document: the player copies it again when it
    /// changed, and the presentation's page settings and frames follow.
    pub fn sync(&mut self, doc: &Arc<Document>, now: f64) {
        self.player.borrow_mut().sync(doc, now);
        self.refresh();
    }

    /// Lay the player's copy out for the screen again.
    pub fn relayout(&mut self) {
        self.player.borrow_mut().relayout();
    }

    /// Close the presentation, telling the host so the shell can unmount it.
    /// Closing one that is already closed changes nothing.
    pub fn exit(&mut self) {
        if !self.open {
            return;
        }
        self.open = false;
        self.menu = None;
        self.link_notice = None;
        self.host.exit();
    }

    // -- the options --------------------------------------------------------

    /// Size the prototype another way; the view starts over at its top.
    pub fn set_scale(&mut self, scale: PresentScale) {
        self.options.scale = scale;
        self.pan = Vec2::ZERO;
    }

    /// The scale after this one (Z), wrapping round: on a device there is no
    /// Fit width.
    pub fn cycle_scale(&mut self) {
        self.set_scale(self.options.scale.next(self.settings.device()));
    }

    /// Draw or hide the device's body around its screen.
    pub fn toggle_device_frame(&mut self) {
        self.options.device_frame = !self.options.device_frame;
    }

    /// Turn the comment mode on or off; the comments sidebar follows it.
    pub fn toggle_comments(&mut self) {
        let on = !self.options.comments;
        self.options.comments = on;
        self.panels.comments = on;
    }

    /// Show or hide the Inspect panel.
    pub fn toggle_inspect(&mut self) {
        self.panels.inspect = !self.panels.inspect;
    }

    /// Flash the hotspots on a click that hit nothing, or stop.
    pub fn toggle_hotspot_hints(&mut self) {
        self.options.hotspot_hints = !self.options.hotspot_hints;
        self.player.borrow_mut().view.hotspot_hints = self.options.hotspot_hints;
    }

    /// Hide or show the bars.
    pub fn toggle_hide_ui(&mut self) {
        self.options.hide_ui = !self.options.hide_ui;
    }

    /// Open `menu`, or close it when it is already open.
    pub fn toggle_menu(&mut self, menu: NavMenu) {
        self.menu = if self.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
    }

    /// Present on another device (or none), as the device menu asks. A
    /// device has no Fit width, so a view on Fit width goes back to Fit.
    pub fn choose_device(&mut self, choice: DeviceChoice) {
        self.settings.device = choice.device_name().to_owned();
        if !PresentScale::options(self.settings.device()).contains(&self.options.scale) {
            self.set_scale(PresentScale::Fit);
        }
    }

    // -- the link notice ----------------------------------------------------

    /// A link the prototype opened: hold it for the viewer.
    pub fn notice_link(&mut self, url: &str, target: LinkTarget) {
        self.link_notice = Some(LinkNotice {
            url: url.to_owned(),
            target,
            skip: Some(false),
        });
    }

    /// Open the noticed link through the host, and close the notice.
    pub fn open_noticed_link(&mut self) {
        let Some(notice) = self.link_notice.take() else {
            return;
        };
        self.host.open_link(&notice.url);
    }

    /// Close the notice without opening it.
    pub fn dismiss_link_notice(&mut self) {
        self.link_notice = None;
    }

    /// Tick or untick "Don't show this again", when the notice offers it.
    pub fn toggle_link_skip(&mut self) {
        let Some(skip) = self
            .link_notice
            .as_mut()
            .and_then(|notice| notice.skip.as_mut())
        else {
            return;
        };
        *skip = !*skip;
    }

    // -- Escape -------------------------------------------------------------

    /// What Escape would close now: the link notice, then an open menu, then
    /// the comment mode, then the presentation.
    pub fn escape_focus(&self) -> Escape {
        if self.link_notice.is_some() {
            Escape::LinkNotice
        } else if self.menu.is_some() {
            Escape::Menu
        } else if self.options.comments {
            Escape::CommentMode
        } else {
            Escape::Presentation
        }
    }

    /// Close what Escape closes first, and say what it was.
    pub fn escape(&mut self) -> Escape {
        let focus = self.escape_focus();
        match focus {
            Escape::LinkNotice => self.link_notice = None,
            Escape::Menu => self.menu = None,
            Escape::CommentMode => {
                self.options.comments = false;
                self.panels.comments = false;
            }
            Escape::Presentation => self.exit(),
        }
        focus
    }

    // -- what the viewer does -----------------------------------------------

    /// A key press in the prototype, in figcraft's key names (`ArrowRight`,
    /// `Space`, `K`): the player runs the screen's key interactions.
    pub fn key(&mut self, key: &str, now: f64) {
        self.player.borrow_mut().key(key, now);
        self.run_videos(now);
        self.run_overlays(now);
        self.refresh();
    }

    /// A bar or navigation control.
    pub fn chrome(&mut self, action: ChromeAction, now: f64) {
        match action {
            ChromeAction::Bar(BarAction::Close) => self.exit(),
            ChromeAction::Bar(BarAction::Restart) => {
                let start = self.player.borrow().start;
                self.player.borrow_mut().restart(start, now);
                self.menu = None;
                self.refresh();
            }
            ChromeAction::Bar(BarAction::Comments) => self.toggle_comments(),
            ChromeAction::Bar(BarAction::Inspect) => self.toggle_inspect(),
            ChromeAction::Bar(BarAction::HideUi) => self.toggle_hide_ui(),
            ChromeAction::Bar(BarAction::Responsive(on)) => self.settings.responsive = on,
            // Presenting in a window of its own, popping out and presenting
            // full-window are the shell's; the base changes nothing for them.
            ChromeAction::Bar(_) => {}
            ChromeAction::Nav(NavAction::Previous) => self.step_frame(-1, now),
            ChromeAction::Nav(NavAction::Next) => self.step_frame(1, now),
            ChromeAction::Nav(NavAction::Menu(menu)) => self.toggle_menu(menu),
            ChromeAction::Nav(NavAction::Device(choice)) => self.choose_device(choice),
            ChromeAction::Nav(NavAction::Scale(scale)) => self.set_scale(scale),
        }
    }

    /// What the bars know at this frame.
    pub fn bars(&self) -> BarState {
        let mut bars = BarState::new(&self.frames, self.current(), self.settings.clone());
        bars.scale = self.options.scale;
        bars.hide_ui = self.options.hide_ui;
        bars.comments = self.panels.comments;
        bars.inspect = self.panels.inspect;
        // The presentation shows its own file and can change how it shows it
        // (device, scale) without writing the file.
        bars.comments_available = true;
        bars.live = false;
        bars.pop = false;
        bars.view_only = false;
        bars.menu = self.menu;
        bars
    }

    // -- the Inspect panel ---------------------------------------------------

    /// The Inspect panel: the layer under the pointer's properties, and the videos on show.
    pub fn inspect_element(&self) -> AnyElement {
        let mut column = div()
            .id("present-inspect")
            .debug_selector(|| "present-inspect".to_owned())
            .absolute()
            .right(px(0.0))
            .top(px(40.0))
            .bottom(px(0.0))
            .w(px(240.0))
            .flex()
            .flex_col()
            .gap_1()
            .p(px(12.0))
            .overflow_y_scroll()
            .bg(rgb(theme::tokens_now().panel))
            .border_l_1()
            .border_color(rgb(theme::tokens_now().border));
        let doc = self.player.borrow().doc().cloned();
        match (self.inspected, doc) {
            (Some(id), Some(doc)) if doc.node(id).is_some() => {
                let name = doc
                    .node(id)
                    .map(|node| node.name.clone())
                    .unwrap_or_default();
                column = column.child(present_title(&name));
                for section in figcraft_engine::devinspect::properties(&doc, id) {
                    column = column.child(present_title(section.title));
                    for row in section.rows {
                        column = column.child(present_prop(&row));
                    }
                }
            }
            _ => column = column.child(present_hint("Hover a layer to see its properties")),
        }
        column = column.child(
            div()
                .id("present-inspect-videos")
                .debug_selector(|| "present-inspect-videos".to_owned())
                .child(present_title("Videos")),
        );
        let videos = self.media_json();
        if videos.as_array().is_none_or(|list| list.is_empty()) {
            column = column.child(present_hint("No videos on this screen."));
        }
        for video in videos.as_array().into_iter().flatten() {
            let id = video["id"].as_u64().unwrap_or(0);
            let fill = video["fill"].as_u64().unwrap_or(0);
            let time = video["time"].as_f64().unwrap_or(0.0);
            let playing = video["playing"].as_bool().unwrap_or(false);
            column = column.child(present_hint(&format!(
                "Layer {id} · fill {fill} · {time:.2}s{}",
                if playing { " (playing)" } else { "" }
            )));
        }
        column.into_any_element()
    }

    // -- interior -----------------------------------------------------------

    /// Step to the frame before (`-1`) or after (`1`) the presented one in the
    /// flow, when there is one.
    fn step_frame(&mut self, step: isize, now: f64) {
        let position = Position::of(&self.frames, self.current());
        let index = if step < 0 {
            position.previous()
        } else {
            position.next()
        };
        let Some(frame) = index.and_then(|index| self.frames.get(index).copied()) else {
            return;
        };
        self.player.borrow_mut().go(frame, now);
        self.refresh();
    }

    /// Run the video actions interactions queued on the player, on the media.
    fn run_videos(&mut self, now: f64) {
        let videos = std::mem::take(&mut self.player.borrow_mut().videos);
        if videos.is_empty() {
            return;
        }
        let Some(doc) = self.player.borrow().doc().cloned() else {
            return;
        };
        for (dest, op, secs) in videos {
            self.video_action(&doc, dest, op, secs, now);
        }
    }

    /// Run the overlay actions interactions queued on the player.
    fn run_overlays(&mut self, now: f64) {
        let actions = std::mem::take(&mut self.player.borrow_mut().overlays);
        if actions.is_empty() {
            return;
        }
        let Some(doc) = self.player.borrow().doc().cloned() else {
            return;
        };
        for action in actions {
            match action {
                OverlayAction::Open {
                    node,
                    dest,
                    position,
                    close_on_outside,
                    background,
                    offset,
                    anchor,
                    motion,
                } => {
                    let mut state = OverlayState::new(dest, now, motion.dur);
                    state.position = position;
                    state.close_on_outside = close_on_outside;
                    state.background = background;
                    state.anchor = doc.world_bounds(node);
                    state.offset = offset.map(|[x, y]| Vec2::new(x, y));
                    state.anchor_to = anchor;
                    state.transition = motion.transition;
                    state.easing = motion.easing;
                    self.open_overlay(&doc, state);
                }
                OverlayAction::Swap { node, dest, motion } => {
                    if self.swap_overlay(
                        &doc,
                        dest,
                        now,
                        motion.transition,
                        motion.dur,
                        motion.easing,
                    ) {
                        if let Some(top) = self.overlays.last_mut().filter(|o| o.anchor.is_none()) {
                            top.anchor = doc.world_bounds(node);
                        }
                    }
                }
                OverlayAction::Close => {
                    self.close_overlay(now);
                }
            }
        }
        self.rev += 1;
    }

    /// Read the page settings and the flow's frames off the player's copy.
    fn refresh(&mut self) {
        let (frame, settings, frames) = {
            let player = self.player.borrow();
            let Some(doc) = player.doc() else {
                return;
            };
            let frame = player.current;
            (frame, page_settings(doc, frame), page_frames(doc, frame))
        };
        self.settings = settings;
        self.frames = frames;
        if !self.frames.contains(&frame) {
            self.frames.push(frame);
        }
    }
}

// ---------------------------------------------------------------------------
// The window
// ---------------------------------------------------------------------------

/// The presentation in a window: the prototype on its device, the bars over
/// it, and the input it takes.
///
/// The presenter is shared with the callbacks rather than copied: the
/// window's chrome and keys change the same presentation the next frame
/// draws. The host's `exit` must not re-enter the presenter (see [`Host`]).
pub fn present_element(
    presenter: Rc<RefCell<Presenter>>,
    focus: FocusHandle,
) -> impl gpui::IntoElement {
    let (player, bars, view, pan, overlays, closing, media, smart, now) = {
        let presenter = presenter.borrow();
        // While a smart animate plays, the screen drawn is the interpolation of
        // the two documents, not the one it lands on.
        let smart = presenter
            .anim
            .as_ref()
            .filter(|anim| {
                matches!(anim.transition, Transition::SmartAnimate)
                    && anim.progress(presenter.clock) < 1.0
            })
            .and_then(|anim| {
                let player = presenter.player.borrow();
                let doc = player.doc()?;
                Some(super::present_transition::smart_interpolate(
                    &anim.from_doc,
                    anim.from_frame,
                    doc,
                    player.current,
                    f64::from(anim.eased(presenter.clock)),
                ))
            });
        (
            Rc::clone(&presenter.player),
            presenter.bars(),
            presenter.view(),
            presenter.pan,
            presenter.overlays.clone(),
            presenter.closing.clone(),
            presenter.media.clone(),
            smart,
            presenter.clock,
        )
    };
    let on_chrome = {
        let presenter = Rc::clone(&presenter);
        move |action| {
            let now = presenter.borrow().clock;
            presenter.borrow_mut().chrome(action, now);
        }
    };
    let on_key = {
        let presenter = Rc::clone(&presenter);
        move |key: &str| {
            let now = presenter.borrow().clock;
            presenter.borrow_mut().key(key, now);
        }
    };
    let inspect = {
        let presenter = presenter.borrow();
        presenter
            .panels()
            .inspect
            .then(|| presenter.inspect_element())
    };
    let layer = PresentPlayerLayer::new(player, focus, bars)
        .view(view)
        .pan(pan)
        .overlays(overlays, closing, now)
        .media(media)
        .smart(smart)
        .presenter(Some(Rc::clone(&presenter)))
        .on_chrome(on_chrome)
        .on_key(on_key)
        .element();
    div().child(layer).children(inspect).into_any_element()
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// The prototype settings of the page holding `id` (the defaults when there is
/// none).
fn page_settings(doc: &Document, id: NodeId) -> PrototypeSettings {
    doc.page_of(id)
        .and_then(|page| doc.node(page))
        .and_then(|node| match &node.kind {
            NodeKind::Page { prototype, .. } => Some(prototype.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The top-most visible layer of `root` (it included) under the screen point `q`.
pub fn layer_at(doc: &Document, root: NodeId, place: &Place, q: Point) -> Option<NodeId> {
    let mut hidden: std::collections::HashSet<NodeId> = std::collections::HashSet::new();
    let mut hit = None;
    for id in doc.subtree(root) {
        let Some(n) = doc.node(id) else { continue };
        if !n.visible || n.parent.is_some_and(|p| hidden.contains(&p)) {
            hidden.insert(id);
            continue;
        }
        if doc
            .world_bounds(id)
            .is_some_and(|b| place.rect(b).contains(q))
        {
            hit = Some(id);
        }
    }
    hit
}

/// The top-level frames of the page holding `frame`, in reading order.
fn page_frames(doc: &Document, frame: NodeId) -> Vec<NodeId> {
    let Some(page) = doc.page_of(frame).and_then(|page| doc.node(page)) else {
        return Vec::new();
    };
    page.children
        .iter()
        .copied()
        .filter(|id| {
            doc.node(*id)
                .is_some_and(|node| matches!(&node.kind, NodeKind::Frame))
        })
        .collect()
}

// ---------------------------------------------------------------------------
// The Inspect panel's parts
// ---------------------------------------------------------------------------

/// A panel heading.
fn present_title(text: &str) -> AnyElement {
    div()
        .text_xs()
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(rgb(theme::tokens_now().text))
        .child(text.to_owned())
        .into_any_element()
}

/// A muted line.
fn present_hint(text: &str) -> AnyElement {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text.to_owned())
        .into_any_element()
}

/// One Inspect property: its swatch when it has a colour, then its label and value.
fn present_prop(row: &figcraft_engine::devinspect::Prop) -> AnyElement {
    let mut line = div().flex().items_center().gap_1().text_xs();
    if let Some([r, g, b, a]) = row
        .color
        .as_deref()
        .and_then(figcraft_doc::color::Color::from_hex)
        .map(|color| color.to_rgba8())
    {
        line = line.child(div().w(px(10.0)).h(px(10.0)).rounded_sm().bg(rgba(
            (u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | u32::from(a),
        )));
    }
    line.child(
        div()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(format!("{}: {}", row.label, row.value)),
    )
    .into_any_element()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use figcraft_doc::NodeKind;
    use figcraft_engine::Session;
    use gpui::{
        div, point, px, size, Context, IntoElement, ParentElement, Render, Styled, TestAppContext,
        Window,
    };

    use super::*;

    /// A host that records what it was asked to do.
    #[derive(Default)]
    struct TestHost {
        exits: Cell<usize>,
        links: RefCell<Vec<String>>,
    }

    impl Host for TestHost {
        fn exit(&self) {
            self.exits.set(self.exits.get() + 1);
        }

        fn open_link(&self, url: &str) {
            self.links.borrow_mut().push(url.to_owned());
        }
    }

    /// A document with two sibling frames on its first page.
    fn two_frames() -> (Session, Arc<Document>, NodeId, NodeId) {
        let session = Session::new();
        let mut doc = Document::clone(&session.docs[session.active].doc);
        let page = doc.first_page().unwrap();
        let a = doc
            .create(page, NodeKind::Frame, "A", 0.0, 0.0, 100.0, 100.0)
            .unwrap();
        let b = doc
            .create(page, NodeKind::Frame, "B", 120.0, 0.0, 100.0, 100.0)
            .unwrap();
        (session, Arc::new(doc), a, b)
    }

    /// A presenter on frame `a`, and its host.
    fn started() -> (
        Session,
        Arc<Document>,
        NodeId,
        NodeId,
        Presenter,
        Rc<TestHost>,
    ) {
        let (session, doc, a, b) = two_frames();
        let host = Rc::new(TestHost::default());
        let presenter = Presenter::start(&doc, a, 0.0, host.clone());
        (session, doc, a, b, presenter, host)
    }

    #[test]
    fn start_opens_and_exit_closes_once() {
        let (_session, _doc, a, b, mut presenter, host) = started();
        assert!(presenter.is_open());
        assert_eq!(presenter.current(), a);
        assert_eq!(presenter.frames(), [a, b]);
        presenter.exit();
        assert!(!presenter.is_open());
        assert_eq!(host.exits.get(), 1);
        presenter.exit();
        assert_eq!(host.exits.get(), 1, "a closed presentation stays closed");
    }

    #[test]
    fn z_cycles_every_scale_option_and_wraps() {
        let (_session, _doc, _a, _b, mut presenter, _host) = started();
        assert_eq!(presenter.options().scale, PresentScale::Fit);
        for expected in [
            PresentScale::FitWidth,
            PresentScale::Fill,
            PresentScale::Actual,
            PresentScale::Fit,
        ] {
            presenter.cycle_scale();
            assert_eq!(presenter.options().scale, expected);
        }
    }

    #[test]
    fn a_device_drops_fit_width_and_moves_off_it() {
        let (_session, _doc, _a, _b, mut presenter, _host) = started();
        presenter.set_scale(PresentScale::FitWidth);
        assert_eq!(presenter.view().scale, PresentScale::FitWidth);
        let device = PrototypeSettings::DEVICES[0].name;
        presenter.choose_device(DeviceChoice::Preset(device));
        assert_eq!(
            presenter.options().scale,
            PresentScale::Fit,
            "a device has no Fit width"
        );
        presenter.cycle_scale();
        assert_eq!(presenter.options().scale, PresentScale::Fill);
        presenter.set_scale(PresentScale::Actual);
        assert_eq!(presenter.view().scale, PresentScale::Actual);
    }

    #[test]
    fn escape_closes_the_notice_then_the_menu_then_comment_mode_then_the_presentation() {
        let (_session, _doc, _a, _b, mut presenter, host) = started();
        presenter.notice_link("https://example.com", LinkTarget::NewTab);
        presenter.toggle_menu(NavMenu::Scale);
        presenter.toggle_comments();

        assert_eq!(presenter.escape(), Escape::LinkNotice);
        assert!(presenter.is_open());
        assert_eq!(presenter.escape_focus(), Escape::Menu);
        assert_eq!(presenter.escape(), Escape::Menu);
        assert!(presenter.is_open());
        assert_eq!(presenter.escape(), Escape::CommentMode);
        assert!(presenter.is_open());
        assert!(!presenter.panels().comments);
        assert_eq!(presenter.escape(), Escape::Presentation);
        assert!(!presenter.is_open());
        assert_eq!(host.exits.get(), 1);
    }

    #[test]
    fn the_link_notice_opens_through_the_host() {
        let (_session, _doc, _a, _b, mut presenter, host) = started();
        presenter.notice_link("https://example.com", LinkTarget::NewTab);
        let notice = presenter.link_notice().cloned().unwrap();
        assert_eq!(notice.target, LinkTarget::NewTab);
        assert_eq!(notice.skip, Some(false));
        presenter.toggle_link_skip();
        assert_eq!(presenter.link_notice().unwrap().skip, Some(true));
        presenter.open_noticed_link();
        assert_eq!(host.links.borrow().as_slice(), ["https://example.com"]);
        assert!(presenter.link_notice().is_none());
    }

    #[test]
    fn the_bars_show_the_presented_frame_and_the_options() {
        let (_session, _doc, a, b, mut presenter, _host) = started();
        let bars = presenter.bars();
        assert_eq!(bars.frames, [a, b]);
        assert_eq!(bars.current, a);
        assert!(!bars.hide_ui);
        presenter.toggle_hide_ui();
        presenter.toggle_inspect();
        presenter.toggle_menu(NavMenu::Device);
        let bars = presenter.bars();
        assert!(bars.hide_ui);
        assert!(bars.inspect);
        assert_eq!(bars.menu, Some(NavMenu::Device));
    }

    #[test]
    fn a_chrome_step_moves_through_the_flow() {
        let (_session, _doc, a, b, mut presenter, _host) = started();
        presenter.chrome(ChromeAction::Nav(NavAction::Next), 1.0);
        assert_eq!(presenter.current(), b);
        presenter.chrome(ChromeAction::Nav(NavAction::Previous), 2.0);
        assert_eq!(presenter.current(), a);
    }

    /// The window holding a presentation.
    struct WindowView {
        presenter: Rc<RefCell<Presenter>>,
        focus: FocusHandle,
    }

    impl Render for WindowView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(1200.0)).h(px(900.0)).child(present_element(
                Rc::clone(&self.presenter),
                self.focus.clone(),
            ))
        }
    }

    #[test]
    fn the_layer_under_the_pointer_is_the_top_most_one() {
        let mut doc = Document::new("layers");
        let page = doc.pages[0];
        let frame = doc
            .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        let child = doc
            .create(frame, NodeKind::Rectangle, "Child", 10.0, 10.0, 20.0, 20.0)
            .expect("a layer");
        let place = Place::centered(
            doc.world_bounds(frame).expect("the frame"),
            Point::new(200.0, 150.0),
            1.0,
        );
        let at = |x: f64, y: f64| layer_at(&doc, frame, &place, Point::new(x, y));
        // The frame's screen box is (150, 100) to (250, 200).
        assert_eq!(
            at(155.0, 105.0),
            Some(frame),
            "the frame where nothing covers it"
        );
        assert_eq!(at(165.0, 115.0), Some(child), "the child over the frame");
        assert_eq!(at(10.0, 10.0), None, "outside the frame is nothing");
    }

    #[gpui::test]
    fn the_window_mounts_the_player_and_its_bars(cx: &mut TestAppContext) {
        let (_session, doc, a, _b) = two_frames();
        let host = Rc::new(TestHost::default());
        let presenter = Presenter::start(&doc, a, 0.0, host).shared();
        let (view, window) = crate::engine::ui::test_window(cx, move |_, cx| WindowView {
            presenter,
            focus: cx.focus_handle(),
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        for id in [
            "present-player",
            "present-top-bar",
            "present-nav-bar",
            "present-back",
            "present-next",
            "present-counter",
            "present-device",
            "present-scale",
        ] {
            assert!(window.debug_bounds(id).is_some(), "{id} is drawn");
        }
    }

    #[gpui::test]
    fn the_inspect_panel_draws_beside_the_prototype(cx: &mut TestAppContext) {
        let (_session, doc, a, _b) = two_frames();
        let host = Rc::new(TestHost::default());
        let mut presenter = Presenter::start(&doc, a, 0.0, host);
        presenter.toggle_inspect();
        let presenter = presenter.shared();
        let (view, window) = crate::engine::ui::test_window(cx, move |_, cx| WindowView {
            presenter,
            focus: cx.focus_handle(),
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("present-inspect").is_some(),
            "the Inspect panel is beside the prototype"
        );
        assert!(
            window.debug_bounds("present-inspect-videos").is_some(),
            "it shows the videos section"
        );
    }

    #[gpui::test]
    fn a_smart_animate_draws_its_interpolated_screen(cx: &mut TestAppContext) {
        let (_session, doc, a, b) = two_frames();
        let host = Rc::new(TestHost::default());
        let mut presenter = Presenter::start(&doc, a, 0.0, host);
        presenter.chrome(ChromeAction::Nav(NavAction::Next), 0.0);
        assert_eq!(presenter.current(), b);
        presenter.anim = Some(Anim {
            from_doc: (*doc).clone(),
            from_frame: a,
            transition: Transition::SmartAnimate,
            start: 0.0,
            dur: 2.0,
            easing: Easing::Linear,
            follow: None,
            shown: true,
        });
        presenter.tick(1.0);
        let presenter = presenter.shared();
        let (view, window) = crate::engine::ui::test_window(cx, move |_, cx| WindowView {
            presenter,
            focus: cx.focus_handle(),
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("present-player").is_some(),
            "the interpolated screen is painted"
        );
        let detail = window
            .update(|_, app| view.read_with(app, |view, _| view.presenter.borrow().anim_detail));
        assert!(
            (crate::engine::present_draw::ANIM_DETAIL_MIN..=1.0).contains(&detail),
            "the measured frame cost keeps the detail in range: {detail}"
        );
    }

    #[test]
    fn an_overlay_opening_resets_only_its_own_videos() {
        let mut doc = Document::new("media");
        let page = doc.pages[0];
        let root = doc
            .create(page, NodeKind::Frame, "Overlay", 0.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        let inside = doc
            .create(root, NodeKind::Rectangle, "Inside", 0.0, 0.0, 10.0, 10.0)
            .expect("a layer");
        let other_page = doc.add_page("Page 2");
        let outside = doc
            .create(
                other_page,
                NodeKind::Rectangle,
                "Outside",
                0.0,
                0.0,
                10.0,
                10.0,
            )
            .expect("a layer");
        let doc = Arc::new(doc);
        let mut presenter = Presenter::start(&doc, root, 0.0, Rc::new(TestHost::default()));
        presenter.media.insert(inside, Media::default());
        presenter.media.insert(outside, Media::default());
        presenter.media_seen.insert((inside, 0), 3);
        presenter.media_seen.insert((outside, 0), 3);
        presenter.reset_media_in(&doc, root);
        assert!(
            !presenter.media.contains_key(&inside),
            "the overlay's video starts over"
        );
        assert!(
            presenter.media.contains_key(&outside),
            "another page's stays"
        );
        assert!(!presenter.media_seen.contains_key(&(inside, 0)));
        assert!(presenter.media_seen.contains_key(&(outside, 0)));
    }

    #[test]
    fn overlays_draw_in_order_with_closing_ones_first() {
        let doc = Arc::new(Document::new("overlays"));
        let mut presenter = Presenter::start(&doc, doc.pages[0], 0.0, Rc::new(TestHost::default()));
        presenter
            .overlays
            .push(OverlayState::new(NodeId(2), 10.0, 2.0));
        presenter
            .closing
            .push((12.0, OverlayState::new(NodeId(3), 10.0, 2.0)));
        let at = presenter.overlays_at(12.5);
        assert_eq!(at.len(), 2);
        assert_eq!(at[0].1.id, NodeId(3), "the closing one draws first");
        assert!((at[0].0 - 0.75).abs() < 1e-9, "closing runs backwards");
        assert!(
            (at[1].0 - 1.0).abs() < 1e-9,
            "the open one has finished opening"
        );
        assert_eq!(
            presenter.overlays_at(14.0).len(),
            1,
            "a finished closing is gone"
        );
    }

    #[test]
    fn closing_an_overlay_mid_opening_reverses_from_where_it_got_to() {
        let doc = Arc::new(Document::new("close"));
        let mut presenter = Presenter::start(&doc, doc.pages[0], 0.0, Rc::new(TestHost::default()));
        presenter
            .overlays
            .push(OverlayState::new(NodeId(2), 10.0, 2.0));
        // Halfway through opening at 11, closing it starts the reverse from there.
        assert!(presenter.close_overlay(11.0));
        assert!(presenter.overlays.is_empty());
        let (at, _) = presenter.closing[0];
        assert!(
            (at - 10.0).abs() < 1e-9,
            "the reverse starts at the opening"
        );
        let at = presenter.overlays_at(11.5);
        assert!((at[0].0 - 0.25).abs() < 1e-9, "a quarter left showing");
        presenter.prune_closing(12.0);
        assert!(presenter.closing.is_empty(), "the finished close is gone");
        assert!(!presenter.close_overlay(13.0), "nothing left to close");
    }

    #[test]
    fn an_instant_overlay_does_not_animate_out() {
        let doc = Arc::new(Document::new("instant"));
        let mut presenter = Presenter::start(&doc, doc.pages[0], 0.0, Rc::new(TestHost::default()));
        let mut overlay = OverlayState::new(NodeId(2), 10.0, 2.0);
        overlay.transition = Transition::Instant;
        presenter.overlays.push(overlay);
        assert!(presenter.close_overlay(10.5));
        assert!(presenter.closing.is_empty(), "an instant overlay just goes");
    }

    #[test]
    fn opening_an_overlay_starts_its_media_over() {
        use figcraft_doc::proto::Direction;

        let mut doc = Document::new("open");
        let page = doc.first_page().unwrap();
        let overlay = doc
            .create(page, NodeKind::Frame, "Overlay", 0.0, 0.0, 100.0, 100.0)
            .unwrap();
        let inside = doc
            .create(overlay, NodeKind::Rectangle, "Inside", 0.0, 0.0, 10.0, 10.0)
            .unwrap();
        let doc = Arc::new(doc);
        let mut presenter = Presenter::start(&doc, overlay, 0.0, Rc::new(TestHost::default()));
        presenter.media.insert(inside, Media::default());
        let mut state = OverlayState::new(overlay, 5.0, 1.0);
        state.transition = Transition::MoveIn {
            direction: Direction::Left,
        };
        assert!(presenter.open_overlay(&doc, state));
        assert_eq!(presenter.overlays.len(), 1);
        assert_eq!(
            presenter.overlays[0].transition,
            Transition::MoveIn {
                direction: Direction::Left
            }
        );
        assert!(
            !presenter.media.contains_key(&inside),
            "the overlay's video starts over"
        );
        assert!(
            !presenter.open_overlay(&doc, OverlayState::new(NodeId(999), 0.0, 1.0)),
            "a layer the document lost does not open"
        );
        assert_eq!(presenter.overlays.len(), 1);
    }

    #[test]
    fn swapping_an_overlay_replaces_the_top_one() {
        let mut doc = Document::new("swap");
        let page = doc.first_page().unwrap();
        let one = doc
            .create(page, NodeKind::Rectangle, "One", 0.0, 0.0, 10.0, 10.0)
            .unwrap();
        let two = doc
            .create(page, NodeKind::Rectangle, "Two", 0.0, 0.0, 10.0, 10.0)
            .unwrap();
        let doc = Arc::new(doc);
        let mut presenter = Presenter::start(&doc, page, 0.0, Rc::new(TestHost::default()));
        assert!(presenter.swap_overlay(&doc, one, 4.0, Transition::Dissolve, 2.0, Easing::EaseOut));
        assert_eq!(presenter.overlays[0].id, one, "with none open it opens one");
        assert_eq!(presenter.overlays[0].opened, 4.0);
        assert!(presenter.swap_overlay(&doc, two, 6.0, Transition::Instant, 1.0, Easing::Linear));
        assert_eq!(presenter.overlays.len(), 1, "the top one is replaced");
        assert_eq!(presenter.overlays[0].id, two);
        assert_eq!(presenter.overlays[0].opened, 6.0);
        assert_eq!(presenter.overlays[0].transition, Transition::Instant);
        assert!(!presenter.swap_overlay(
            &doc,
            NodeId(999),
            7.0,
            Transition::Dissolve,
            1.0,
            Easing::Linear
        ));
        assert_eq!(
            presenter.overlays[0].id, two,
            "a lost layer changes nothing"
        );
    }

    #[test]
    fn an_overlay_places_by_its_transition_and_easing() {
        let mut overlay = OverlayState::new(NodeId(1), 0.0, 2.0);
        assert_eq!(overlay.placement(1.0).to_alpha, 0.5, "a dissolve fades in");
        overlay.transition = Transition::Instant;
        assert_eq!(
            overlay.placement(0.0).to_alpha,
            1.0,
            "an instant overlay is the end of a dissolve"
        );
        overlay.transition = Transition::MoveIn {
            direction: figcraft_doc::proto::Direction::Left,
        };
        assert_eq!(
            overlay.placement(1.0).to_off,
            (0.5, 0.0),
            "half way in from the right"
        );
    }

    #[test]
    fn the_detail_is_moving_until_its_view_settles() {
        let doc = Arc::new(Document::new("detail"));
        let presenter = Presenter::start(&doc, doc.pages[0], 0.0, Rc::new(TestHost::default()));
        let mut presenter = presenter;
        let view = Rect::new(0.0, 0.0, 10.0, 10.0);
        assert!(
            !presenter.detail_moving(view, 2.0),
            "the first view is recorded, not a change"
        );
        assert!(
            !presenter.detail_moving(view, 2.0),
            "the same view is still"
        );
        assert!(
            presenter.detail_moving(Rect::new(0.0, 0.0, 11.0, 10.0), 2.0),
            "a new area moved it"
        );
        assert!(
            presenter.detail_moving(Rect::new(0.0, 0.0, 11.0, 10.0), 3.0),
            "a new scale moved it"
        );
        presenter.fling = Some(Fling {
            target: Scroller::View,
            vel: (1.0, 0.0),
            decay: 1.0,
            bounce: false,
            at: 0.0,
        });
        assert!(
            presenter.detail_moving(Rect::new(0.0, 0.0, 11.0, 10.0), 3.0),
            "a fling moves it"
        );
    }

    #[test]
    fn a_slow_first_frame_lowers_the_detail_and_delays_the_clock() {
        let doc = Arc::new(Document::new("anim"));
        let mut presenter =
            Presenter::start(&doc, doc.pages[0], 10.0, Rc::new(TestHost::default()));
        presenter.anim = Some(Anim {
            from_doc: (*doc).clone(),
            from_frame: doc.pages[0],
            transition: Transition::Dissolve,
            start: 10.0,
            dur: 1.0,
            easing: Easing::Linear,
            follow: None,
            shown: false,
        });
        presenter.anim_detail = 1.0;
        presenter.note_anim_frame(10.0, Some(48.0));
        assert_eq!(presenter.render_ms, 48.0);
        assert_eq!(
            presenter.anim_detail, 0.5,
            "four times the budget is half the side"
        );
        let anim = presenter.anim.as_ref().expect("an animation");
        assert!(anim.shown);
        assert_eq!(
            anim.start, 10.048,
            "the first frame's time is not cut from the motion"
        );
        // A later frame does not move the clock.
        presenter.note_anim_frame(12.0, Some(12.0));
        assert_eq!(presenter.anim.as_ref().expect("an animation").start, 10.048);
    }

    #[test]
    fn a_presentation_starts_with_nothing_playing() {
        let doc = Arc::new(Document::new("present"));
        let presenter = Presenter::start(&doc, doc.pages[0], 5.0, Rc::new(TestHost::default()));
        assert!(presenter.anim.is_none());
        assert!(presenter.fling.is_none());
        assert!(presenter.drag_scroll.is_none());
        assert!(presenter.wheel.is_none());
        assert!(presenter.last_view.is_none());
        assert!(!presenter.flashing(5.0));
    }

    #[test]
    fn a_flash_shows_until_its_end() {
        let doc = Arc::new(Document::new("flash"));
        let mut presenter = Presenter::start(&doc, doc.pages[0], 0.0, Rc::new(TestHost::default()));
        assert!(!presenter.flashing(0.0));
        presenter.flash_until = 2.0;
        assert!(presenter.flashing(1.0));
        assert!(!presenter.flashing(2.0), "it ends at its time");
    }

    #[test]
    fn a_tick_moves_the_clock_and_drains_queued_video_actions() {
        use figcraft_doc::proto::VideoOp;

        let doc = Arc::new(Document::new("videos"));
        let mut presenter = Presenter::start(&doc, doc.pages[0], 0.0, Rc::new(TestHost::default()));
        presenter
            .player
            .borrow_mut()
            .videos
            .push((doc.pages[0], VideoOp::Play, 0.0));
        assert!(
            !presenter.tick(3.0),
            "no media trigger comes round on a frame without videos"
        );
        assert_eq!(presenter.clock(), 3.0);
        assert!(
            presenter.player.borrow().videos.is_empty(),
            "the queued action is run and drained"
        );
        assert!(presenter.media.is_empty(), "the layer has no video");
    }

    #[test]
    fn the_detail_is_asked_for_once_still_and_kept_while_it_covers() {
        let mut doc = Document::new("detail");
        let page = doc.pages[0];
        let frame = doc
            .create(page, NodeKind::Frame, "Tall", 0.0, 0.0, 1440.0, 9701.0)
            .expect("a frame");
        let doc = Arc::new(doc);
        let mut presenter = Presenter::start(&doc, frame, 0.0, Rc::new(TestHost::default()));
        let whole = doc.world_bounds(frame).expect("the frame");
        let visible = Rect::new(0.0, 0.0, 1440.0, 860.0);
        let side = 16_382.0;
        assert!(
            presenter
                .detail_texture(&doc, frame, 2.0, whole, visible, true, 0.0, side)
                .is_none(),
            "a moving view asks for nothing"
        );
        assert!(presenter.detail_asked.is_none());
        assert!(
            presenter
                .detail_texture(&doc, frame, 2.0, whole, visible, false, 0.0, side)
                .is_none(),
            "the first still view asks, and has nothing yet"
        );
        let asked = presenter.detail_asked.expect("it asked for a detail");
        presenter.settle_detail();
        let detail = presenter
            .detail_texture(&doc, frame, 2.0, whole, visible, false, 0.0, side)
            .expect("the rendered detail is in");
        assert!(
            detail.bounds.x0 <= visible.x0
                && detail.bounds.y0 <= visible.y0
                && detail.bounds.x1 >= visible.x1
                && detail.bounds.y1 >= visible.y1,
            "it covers the view: {:?}",
            detail.bounds
        );
        assert!(
            presenter
                .detail_texture(&doc, frame, 2.0, whole, visible, false, 0.0, side)
                .is_some(),
            "it is kept while it covers the view"
        );
        assert_eq!(
            presenter.detail_asked.map(|a| a.seq),
            Some(asked.seq),
            "and is not asked for again"
        );
        // Another pixel scale is another detail: the one in hand is not drawn at it.
        assert!(
            presenter
                .detail_texture(&doc, frame, 3.0, whole, visible, false, 0.0, side)
                .is_none(),
            "a rescaled view has no detail yet"
        );
        assert_ne!(
            presenter.detail_asked.map(|a| a.seq),
            Some(asked.seq),
            "and it asks for a new one"
        );
        // A frame the whole texture already holds at this scale needs no detail.
        let small = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert!(presenter
            .detail_texture(&doc, frame, 2.0, small, small, false, 0.0, side)
            .is_none());
    }

    #[test]
    fn a_key_interaction_opens_and_closes_an_overlay() {
        use figcraft_doc::proto::{Action, Interaction, Trigger};

        let (_session, doc, a, b) = two_frames();
        let mut doc = Document::clone(&doc);
        let interaction = |trigger: Trigger, actions: Vec<Action>| Interaction {
            trigger,
            actions,
            transition: Transition::Dissolve,
            duration_ms: 200,
            easing: Easing::Linear,
            delay_ms: 0,
            bound: Default::default(),
        };
        let node = doc.node_mut(a).expect("the frame");
        node.interactions.push(interaction(
            Trigger::KeyPress { key: "O".into() },
            vec![Action::OpenOverlay {
                dest: b,
                position: OverlayPosition::Center,
                close_on_outside: true,
                background: None,
                offset: None,
                anchor: OverlayAnchor::Screen,
            }],
        ));
        node.interactions.push(interaction(
            Trigger::KeyPress { key: "C".into() },
            vec![Action::CloseOverlay],
        ));
        let doc = Arc::new(doc);
        let mut presenter = Presenter::start(&doc, a, 0.0, Rc::new(TestHost::default()));
        presenter.key("O", 1.0);
        assert_eq!(presenter.overlays.len(), 1, "the key opened the overlay");
        assert_eq!(presenter.overlays[0].id, b);
        assert_eq!(presenter.overlays[0].dur, 0.2);
        assert_eq!(presenter.overlays[0].transition, Transition::Dissolve);
        presenter.key("C", 1.5);
        assert!(presenter.overlays.is_empty(), "the key closed it");
        assert_eq!(presenter.closing.len(), 1, "a dissolve runs out");
    }

    #[test]
    fn a_transition_runs_from_its_start_to_its_end() {
        let anim = |easing| {
            let doc = Document::new("anim");
            Anim {
                from_doc: doc.clone(),
                from_frame: doc.pages[0],
                transition: Transition::Dissolve,
                start: 10.0,
                dur: 2.0,
                easing,
                follow: None,
                shown: false,
            }
        };
        let linear = anim(Easing::Linear);
        assert_eq!(
            linear.progress(9.0),
            0.0,
            "before the start it has not begun"
        );
        assert_eq!(linear.progress(10.0), 0.0);
        assert_eq!(linear.progress(11.0), 0.5);
        assert_eq!(linear.progress(12.0), 1.0);
        assert_eq!(linear.progress(20.0), 1.0, "past the end it stays finished");
        assert!(!linear.finished(11.9));
        assert!(linear.finished(12.0));
        assert_eq!(linear.eased(11.0), 0.5, "linear easing is the progress");
        assert_ne!(
            anim(Easing::EaseInBack).eased(11.0),
            0.5,
            "another easing bends it"
        );
    }
}
