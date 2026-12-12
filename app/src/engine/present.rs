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
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::proto::PrototypeSettings;
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_geom::Vec2;
use gpui::FocusHandle;

use super::present_chrome::{
    BarAction, BarState, ChromeAction, DeviceChoice, NavAction, NavMenu, Position,
};
use super::present_layout::{PresentScale, PresentView};
use super::present_player::{PresentPlayer, PresentPlayerLayer};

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

/// The presentation running in a window: its player, its options and what is
/// open around it.
///
/// The model is plain state; [`present_element`] mounts it by sharing it
/// (`Rc<RefCell<Presenter>>`) with the callbacks the window runs.
pub struct Presenter {
    open: bool,
    player: Rc<RefCell<PresentPlayer>>,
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

    /// Move the clock to `now` (the window calls this each frame).
    pub fn tick(&mut self, now: f64) {
        self.clock = now;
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
    let (player, bars, view, pan) = {
        let presenter = presenter.borrow();
        (
            Rc::clone(&presenter.player),
            presenter.bars(),
            presenter.view(),
            presenter.pan,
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
    PresentPlayerLayer::new(player, focus, bars)
        .view(view)
        .pan(pan)
        .on_chrome(on_chrome)
        .on_key(on_key)
        .element()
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
