//! Present chrome: the presenter's bars, their controls and what they ask for.
//!
//! Ported from figcraft's `ui-egui/src/present/chrome.rs` (and the bar it draws):
//! the same bar actions, the same navigation controls (previous, next, the
//! counter, the device menu, the scale menu), the same enabled rules and the
//! same labels.
//!
//! # The model
//!
//! [`BarState`] is what the bars know at one frame: the flow's frames and the
//! presented one, the page's [`PrototypeSettings`], the scale, which panels are
//! on, and what the presentation may do (change the file, pop out, present
//! only). From it:
//!
//! - [`TopBar::of`] lists the top bar's controls: restart, responsive,
//!   comments, inspect, hide UI, pop out, close ([`BarAction`]);
//! - [`NavigationBar::of`] gives the footer's: the frame steps and their
//!   counter ([`Position`]), the device menu ([`DeviceMenu`]) and the scale
//!   menu ([`ScaleMenu`]), from the presenter's own [`PresentScale`] options.
//!
//! Both are pure data, so the enabled rules and the labels are testable
//! without a window. [`PresentBars`] draws them in GPUI with debug selectors
//! (`present-top-bar`, `present-nav-bar`, `present-back`, …).
//!
//! # What is not here
//!
//! The presenter itself: playing the prototype, the side panels (comments,
//! Inspect) and their layout, the link notice, the preview pane, and the OS
//! windows a presentation can move into. Those are the presenter's own
//! modules; this one is the chrome it mounts.

use figcraft_doc::NodeId;
use figcraft_doc::proto::{Device, PrototypeSettings};

use super::present_layout::PresentScale;

// ---------------------------------------------------------------------------
// What the bars ask for
// ---------------------------------------------------------------------------

/// What the player's top bar asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarAction {
    Close,
    Restart,
    /// Present full-window (from the pane).
    Present,
    /// The full-window presenter's options menu (handled in the bar).
    Options,
    /// Turn responsive presentation on or off (saved in the file: `proto.settings`).
    Responsive(bool),
    /// Show or hide the comments on the presented frame.
    Comments,
    /// Show or hide the Inspect panel.
    Inspect,
    /// Hide UI: hide or show the bars (the Options menu, Cmd/Ctrl+\).
    HideUi,
    /// Move the preview pane into a window of its own, or back over the canvas; move the
    /// presentation in a tab into a window of its own.
    PopOut,
}

/// One of the navigation bar's menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavMenu {
    Device,
    Scale,
}

/// What the navigation bar asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavAction {
    /// Go to the frame before the presented one.
    Previous,
    /// Go to the frame after it.
    Next,
    /// Open or close one of the bar's menus.
    Menu(NavMenu),
    /// Present on another device (or none).
    Device(DeviceChoice),
    /// Size the prototype another way.
    Scale(PresentScale),
}

/// Everything the bars can ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeAction {
    Bar(BarAction),
    Nav(NavAction),
}

impl From<BarAction> for ChromeAction {
    fn from(action: BarAction) -> Self {
        ChromeAction::Bar(action)
    }
}

impl From<NavAction> for ChromeAction {
    fn from(action: NavAction) -> Self {
        ChromeAction::Nav(action)
    }
}

// ---------------------------------------------------------------------------
// The device
// ---------------------------------------------------------------------------

/// The device a menu row presents: none, one of the presets, or a custom size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceChoice {
    None,
    Preset(&'static str),
    Custom,
}

impl DeviceChoice {
    /// The name [`PrototypeSettings::device`] holds for this choice.
    pub fn device_name(self) -> &'static str {
        match self {
            DeviceChoice::None => NO_DEVICE,
            DeviceChoice::Preset(name) => name,
            DeviceChoice::Custom => PrototypeSettings::CUSTOM_DEVICE,
        }
    }
}

/// The name of no device (figcraft's `"None"`).
const NO_DEVICE: &str = "None";

/// The menu button's text: the device picked, or "No device".
pub fn device_label(settings: &PrototypeSettings) -> &str {
    if settings.device.is_empty() || settings.device == NO_DEVICE {
        "No device"
    } else {
        &settings.device
    }
}

/// One row of the device menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceItem {
    /// The row's text: the device's name, with its screen size for a preset.
    pub label: String,
    pub selected: bool,
    pub choice: DeviceChoice,
}

/// A row of the device menu: an item or a separator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeviceRow {
    Item(DeviceItem),
    Separator,
}

/// The device menu of the navigation bar: "No device", every preset, and a
/// custom size, the presented one picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceMenu {
    /// The menu button's text.
    pub label: String,
    pub rows: Vec<DeviceRow>,
}

impl DeviceMenu {
    /// The menu for `settings`' device.
    pub fn of(settings: &PrototypeSettings) -> Self {
        let none = settings.device.is_empty() || settings.device == NO_DEVICE;
        let mut rows = Vec::with_capacity(PrototypeSettings::DEVICES.len() + 4);
        rows.push(DeviceRow::Item(DeviceItem {
            label: "No device".to_owned(),
            selected: none,
            choice: DeviceChoice::None,
        }));
        rows.push(DeviceRow::Separator);
        for device in PrototypeSettings::DEVICES {
            rows.push(DeviceRow::Item(DeviceItem {
                label: format!(
                    "{}  {}×{}",
                    device.name, device.width as u32, device.height as u32
                ),
                selected: settings.device == device.name,
                choice: DeviceChoice::Preset(device.name),
            }));
        }
        rows.push(DeviceRow::Separator);
        rows.push(DeviceRow::Item(DeviceItem {
            label: "Custom size".to_owned(),
            selected: settings.device == PrototypeSettings::CUSTOM_DEVICE,
            choice: DeviceChoice::Custom,
        }));
        Self {
            label: device_label(settings).to_owned(),
            rows,
        }
    }

    /// The menu's items, without its separators.
    pub fn items(&self) -> impl Iterator<Item = &DeviceItem> {
        self.rows.iter().filter_map(|row| match row {
            DeviceRow::Item(item) => Some(item),
            DeviceRow::Separator => None,
        })
    }

    /// The item picked, if one is.
    pub fn selected(&self) -> Option<&DeviceItem> {
        self.items().find(|item| item.selected)
    }
}

// ---------------------------------------------------------------------------
// The scale
// ---------------------------------------------------------------------------

/// A scale option's text.
pub fn scale_label(scale: PresentScale) -> &'static str {
    match scale {
        PresentScale::Fit => "Fit",
        PresentScale::FitWidth => "Fit width",
        PresentScale::Fill => "Fill",
        PresentScale::Actual => "100%",
    }
}

/// One row of the scale menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScaleItem {
    pub scale: PresentScale,
    pub label: &'static str,
    pub selected: bool,
}

/// The scale menu of the navigation bar: the options a device offers (a
/// device has no Fit width), the current one picked.
#[derive(Clone, Debug, PartialEq)]
pub struct ScaleMenu {
    /// The presented device, when one is: it drops Fit width.
    pub device: Option<Device>,
    pub current: PresentScale,
    pub items: Vec<ScaleItem>,
}

impl ScaleMenu {
    /// The menu for `current` on `device`.
    pub fn of(current: PresentScale, device: Option<Device>) -> Self {
        Self {
            device,
            current,
            items: PresentScale::options(device)
                .iter()
                .map(|scale| ScaleItem {
                    scale: *scale,
                    label: scale_label(*scale),
                    selected: *scale == current,
                })
                .collect(),
        }
    }

    /// The menu button's text: the current scale.
    pub fn label(&self) -> &'static str {
        scale_label(self.current)
    }

    /// The option Z picks after this one, wrapping round.
    pub fn next(&self) -> PresentScale {
        self.current.next(self.device)
    }
}

// ---------------------------------------------------------------------------
// The bars
// ---------------------------------------------------------------------------

/// What the presenter's bars know at one frame.
#[derive(Clone, Debug, PartialEq)]
pub struct BarState {
    /// The top frames of the flow the presented frame is in, in order.
    pub frames: Vec<NodeId>,
    /// The presented frame.
    pub current: NodeId,
    /// The page's prototype settings: device, rotation, colour, responsive.
    pub settings: PrototypeSettings,
    /// How the prototype is sized.
    pub scale: PresentScale,
    /// The bars are hidden (Cmd/Ctrl+\).
    pub hide_ui: bool,
    /// The comments sidebar is shown.
    pub comments: bool,
    /// The Inspect panel is shown.
    pub inspect: bool,
    /// The presentation may show the comments of its file (a tab of the file
    /// in front, or a window of its own).
    pub comments_available: bool,
    /// The presentation plays the file in front: it may change it (device,
    /// responsive).
    pub live: bool,
    /// The presentation can move into a window of its own.
    pub pop: bool,
    /// The window only presents: nothing in the file changes.
    pub view_only: bool,
    /// The navigation bar's open menu, if any.
    pub menu: Option<NavMenu>,
}

impl BarState {
    /// The bars at `current`, one of `frames`, on `settings`' page: nothing
    /// shown or picked yet, the bars visible, the presentation of a file that
    /// may not change.
    pub fn new(frames: &[NodeId], current: NodeId, settings: PrototypeSettings) -> Self {
        Self {
            frames: frames.to_vec(),
            current,
            settings,
            scale: PresentScale::Fit,
            hide_ui: false,
            comments: false,
            inspect: false,
            comments_available: false,
            live: false,
            pop: false,
            view_only: false,
            menu: None,
        }
    }

    /// Whether the bars are drawn at all.
    pub fn bars_visible(&self) -> bool {
        !self.hide_ui
    }
}

/// Where the presented frame is in its flow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Position {
    /// The presented frame's place in the flow, when it is one of its frames.
    pub index: Option<usize>,
    /// How many frames the flow has.
    pub total: usize,
}

impl Position {
    /// The place of `current` in `frames`.
    pub fn of(frames: &[NodeId], current: NodeId) -> Self {
        Self {
            index: frames.iter().position(|id| *id == current),
            total: frames.len(),
        }
    }

    /// The frame before the presented one, when there is one.
    pub fn previous(self) -> Option<usize> {
        self.index.and_then(|i| i.checked_sub(1))
    }

    /// The frame after the presented one, when there is one.
    pub fn next(self) -> Option<usize> {
        match self.index {
            Some(i) if i + 1 < self.total => Some(i + 1),
            _ => None,
        }
    }

    /// The counter's text: "2 / 5", or "0 / 5" when the presented frame is not
    /// one of the flow's frames.
    pub fn label(self) -> String {
        format!("{} / {}", self.index.map_or(0, |i| i + 1), self.total)
    }
}

/// One control of the top bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopControl {
    Restart,
    Responsive,
    Comments,
    Inspect,
    HideUi,
    PopOut,
    Close,
}

impl TopControl {
    /// The control's text.
    pub fn label(self) -> &'static str {
        match self {
            TopControl::Restart => "Restart",
            TopControl::Responsive => "Responsive",
            TopControl::Comments => "Comments",
            TopControl::Inspect => "Inspect",
            TopControl::HideUi => "Hide UI",
            TopControl::PopOut => "Pop out",
            TopControl::Close => "Close",
        }
    }

    /// The control's debug selector.
    pub fn debug_id(self) -> &'static str {
        match self {
            TopControl::Restart => "present-restart",
            TopControl::Responsive => "present-responsive",
            TopControl::Comments => "present-comments",
            TopControl::Inspect => "present-inspect",
            TopControl::HideUi => "present-hide-ui",
            TopControl::PopOut => "present-pop-out",
            TopControl::Close => "present-close",
        }
    }
}

/// One control of the top bar, as it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TopItem {
    pub control: TopControl,
    /// What pressing it asks for.
    pub action: BarAction,
    pub enabled: bool,
    /// A toggle that is on.
    pub lit: bool,
}

/// The top bar: the controls at its left end and at its right end.
#[derive(Clone, Debug, PartialEq)]
pub struct TopBar {
    pub leading: Vec<TopItem>,
    pub trailing: Vec<TopItem>,
}

impl TopBar {
    /// The top bar's controls, or none while the UI is hidden.
    pub fn of(state: &BarState) -> Option<Self> {
        if !state.bars_visible() {
            return None;
        }
        let position = Position::of(&state.frames, state.current);
        let leading = vec![TopItem {
            control: TopControl::Restart,
            action: BarAction::Restart,
            enabled: position.total > 0,
            lit: false,
        }];
        let mut trailing = Vec::new();
        if state.live {
            trailing.push(TopItem {
                control: TopControl::Responsive,
                action: BarAction::Responsive(!state.settings.responsive),
                enabled: !state.view_only,
                lit: state.settings.responsive,
            });
        }
        if state.comments_available {
            trailing.push(TopItem {
                control: TopControl::Comments,
                action: BarAction::Comments,
                enabled: !state.view_only,
                lit: state.comments,
            });
        }
        trailing.push(TopItem {
            control: TopControl::Inspect,
            action: BarAction::Inspect,
            enabled: true,
            lit: state.inspect,
        });
        trailing.push(TopItem {
            control: TopControl::HideUi,
            action: BarAction::HideUi,
            enabled: true,
            lit: state.hide_ui,
        });
        if state.pop && !state.view_only {
            trailing.push(TopItem {
                control: TopControl::PopOut,
                action: BarAction::PopOut,
                enabled: true,
                lit: false,
            });
        }
        trailing.push(TopItem {
            control: TopControl::Close,
            action: BarAction::Close,
            enabled: true,
            lit: false,
        });
        Some(Self { leading, trailing })
    }

    /// Every control, left end first.
    pub fn items(&self) -> impl Iterator<Item = &TopItem> {
        self.leading.iter().chain(self.trailing.iter())
    }

    /// One control, when the bar shows it.
    pub fn item(&self, control: TopControl) -> Option<&TopItem> {
        self.items().find(|item| item.control == control)
    }
}

/// The navigation bar: the frame steps, the device menu and the scale menu.
#[derive(Clone, Debug, PartialEq)]
pub struct NavigationBar {
    pub position: Position,
    /// The device menu: only when the presentation is not view-only.
    pub device: Option<DeviceMenu>,
    pub scale: ScaleMenu,
}

impl NavigationBar {
    /// The navigation bar, or none while the UI is hidden.
    pub fn of(state: &BarState) -> Option<Self> {
        if !state.bars_visible() {
            return None;
        }
        Some(Self {
            position: Position::of(&state.frames, state.current),
            device: (!state.view_only).then(|| DeviceMenu::of(&state.settings)),
            scale: ScaleMenu::of(state.scale, state.settings.device()),
        })
    }

    /// Whether the previous frame's step takes input.
    pub fn can_go_back(&self) -> bool {
        self.position.previous().is_some()
    }

    /// Whether the next frame's step takes input.
    pub fn can_go_forward(&self) -> bool {
        self.position.next().is_some()
    }
}

// ---------------------------------------------------------------------------
// Escape
// ---------------------------------------------------------------------------

/// What Escape would close first while presenting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeFocus {
    /// Nothing else is open: the presentation closes.
    Presentation,
    /// A menu is open: it closes.
    Menu,
    /// The comment mode is on: it turns off.
    CommentMode,
    /// A comment thread or draft is open: it closes.
    CommentDraft,
}

impl EscapeFocus {
    /// What Escape asks for at this focus: a menu or a comment draft closes
    /// first, then the comment mode, then the presentation.
    pub fn action(self) -> Option<BarAction> {
        match self {
            EscapeFocus::Presentation => Some(BarAction::Close),
            EscapeFocus::CommentMode => Some(BarAction::Comments),
            EscapeFocus::Menu | EscapeFocus::CommentDraft => None,
        }
    }
}
