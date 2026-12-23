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

use std::rc::Rc;

use figcraft_doc::proto::{Device, PrototypeSettings};
use figcraft_doc::NodeId;
use gpui::{
    canvas, div, point, px, rgb, Div, Hsla, InteractiveElement, IntoElement, ParentElement,
    PathBuilder, Pixels, Stateful, StatefulInteractiveElement, Styled,
};

use super::present_layout::PresentScale;
use crate::theme;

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

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// The height of the presenter's top bar.
const TOP_BAR_H: f32 = 40.0;

/// The distance of the navigation bar from the window's bottom.
const NAV_BOTTOM: f32 = 18.0;

/// The corner radius of the navigation pill.
const PILL_RADIUS: f32 = 9.0;

/// The text size of the chrome.
const CHROME_TEXT: f32 = 12.0;

/// The tallest a menu gets before it scrolls.
const MENU_MAX_H: f32 = 410.0;

/// The narrowest a menu gets.
const MENU_MIN_W: f32 = 212.0;

/// What the bars call when a control is pressed.
type Sink = dyn Fn(ChromeAction);

/// Whether a control takes input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Availability {
    Enabled,
    Disabled,
}

impl Availability {
    /// `Enabled` for true.
    fn of(takes_input: bool) -> Self {
        if takes_input {
            Availability::Enabled
        } else {
            Availability::Disabled
        }
    }

    fn is_enabled(self) -> bool {
        matches!(self, Availability::Enabled)
    }
}

/// Which way a chevron points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Chevron {
    Left,
    Right,
    Down,
}

/// A row of a menu, as drawn.
struct MenuRow {
    id: String,
    label: String,
    selected: bool,
    action: ChromeAction,
}

/// The presenter's bars, ready to draw.
pub struct PresentBars {
    state: BarState,
}

impl PresentBars {
    /// The bars for `state`.
    pub fn new(state: BarState) -> Self {
        Self { state }
    }

    /// The bars as one overlay over the presenter, reporting every press to
    /// `on_action`. Nothing is drawn while the UI is hidden.
    pub fn element(self, on_action: impl Fn(ChromeAction) + 'static) -> impl IntoElement {
        let state = self.state;
        let sink: Rc<Sink> = Rc::new(on_action);
        let mut layer = div()
            .id("present-bars")
            .debug_selector(|| "present-bars".to_owned())
            .absolute()
            .inset_0();
        if let Some(bar) = TopBar::of(&state) {
            layer = layer.child(top_bar(&bar, Rc::clone(&sink)));
        }
        if let Some(nav) = NavigationBar::of(&state) {
            layer = layer.child(navigation_bar(&nav, &state, sink));
        }
        layer
    }
}

/// The top bar: restart at the left, the other controls at the right.
fn top_bar(bar: &TopBar, sink: Rc<Sink>) -> Stateful<Div> {
    let mut left = swiftui_rs::prelude::HStack::new()
        .spacing(8.0)
        .overflow_visible();
    for item in &bar.leading {
        left = left.child(top_button(item, Rc::clone(&sink)));
    }
    let mut right = swiftui_rs::prelude::HStack::new()
        .spacing(8.0)
        .overflow_visible();
    for item in &bar.trailing {
        right = right.child(top_button(item, Rc::clone(&sink)));
    }
    div()
        .id("present-top-bar")
        .debug_selector(|| "present-top-bar".to_owned())
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h(px(TOP_BAR_H))
        .px(px(10.0))
        .flex()
        .items_center()
        .justify_between()
        .bg(rgb(theme::tokens_now().panel))
        .border_b_1()
        .border_color(rgb(theme::tokens_now().border))
        .child(left)
        .child(right)
}

/// One top bar control: a text button, lit while its toggle is on.
fn top_button(item: &TopItem, sink: Rc<Sink>) -> Stateful<Div> {
    let id = item.control.debug_id();
    let action = item.action;
    let availability = Availability::of(item.enabled);
    let mut button = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .h(px(24.0))
        .px(px(8.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_size(px(CHROME_TEXT))
        .text_color(rgb(if availability.is_enabled() {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_tertiary
        }))
        .child(item.control.label());
    if item.lit {
        button = button.bg(rgb(theme::tokens_now().hover));
    }
    if availability.is_enabled() {
        button = button
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(move |_, _, _| sink(ChromeAction::Bar(action)));
    }
    button
}

/// The navigation bar: the frame steps, then the device and scale menus,
/// under any open menu.
fn navigation_bar(nav: &NavigationBar, state: &BarState, sink: Rc<Sink>) -> Stateful<Div> {
    let mut pill = div()
        .id("present-nav-pill")
        .debug_selector(|| "present-nav-pill".to_owned())
        .flex()
        .items_center()
        .gap_1()
        .px(px(8.0))
        .py(px(5.0))
        .rounded(px(PILL_RADIUS))
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .child(step_button(
            "present-back",
            Chevron::Left,
            Availability::of(nav.can_go_back()),
            NavAction::Previous,
            Rc::clone(&sink),
        ))
        .child(
            div()
                .id("present-counter")
                .debug_selector(|| "present-counter".to_owned())
                .px(px(4.0))
                .text_size(px(CHROME_TEXT))
                .text_color(rgb(theme::tokens_now().text))
                .child(nav.position.label()),
        )
        .child(step_button(
            "present-next",
            Chevron::Right,
            Availability::of(nav.can_go_forward()),
            NavAction::Next,
            Rc::clone(&sink),
        ))
        .child(separator(px(16.0)));
    if let Some(device) = &nav.device {
        pill = pill.child(menu_button(
            "present-device",
            &device.label,
            NavMenu::Device,
            Rc::clone(&sink),
        ));
    }
    pill = pill.child(menu_button(
        "present-scale",
        nav.scale.label(),
        NavMenu::Scale,
        Rc::clone(&sink),
    ));
    let mut column = div()
        .id("present-nav-bar")
        .debug_selector(|| "present-nav-bar".to_owned())
        .absolute()
        .bottom(px(NAV_BOTTOM))
        .left_0()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .gap_2();
    if let Some(menu) = state.menu {
        column = column.child(menu_panel(nav, menu, Rc::clone(&sink)));
    }
    column.child(pill)
}

/// One frame step: a chevron button, muted and inert at the flow's ends.
fn step_button(
    id: &'static str,
    chevron: Chevron,
    availability: Availability,
    action: NavAction,
    sink: Rc<Sink>,
) -> Stateful<Div> {
    let mut button = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .w(px(26.0))
        .h(px(24.0))
        .rounded_md()
        .flex()
        .items_center()
        .justify_center()
        .child(chevron_icon(
            chevron,
            if availability.is_enabled() {
                theme::tokens_now().text
            } else {
                theme::tokens_now().text_tertiary
            },
        ));
    if availability.is_enabled() {
        button = button
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(move |_, _, _| sink(ChromeAction::Nav(action)));
    }
    button
}

/// A menu's button: its text and a chevron.
fn menu_button(id: &'static str, label: &str, menu: NavMenu, sink: Rc<Sink>) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .h(px(24.0))
        .px(px(6.0))
        .rounded_md()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(CHROME_TEXT))
        .text_color(rgb(theme::tokens_now().text))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(label.to_owned())
        .child(chevron_icon(
            Chevron::Down,
            theme::tokens_now().text_secondary,
        ))
        .on_click(move |_, _, _| sink(ChromeAction::Nav(NavAction::Menu(menu))))
}

/// An open menu: the device's rows or the scale's options.
fn menu_panel(nav: &NavigationBar, menu: NavMenu, sink: Rc<Sink>) -> Stateful<Div> {
    let id = match menu {
        NavMenu::Device => "present-device-menu",
        NavMenu::Scale => "present-scale-menu",
    };
    let mut panel = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .min_w(px(MENU_MIN_W))
        .max_h(px(MENU_MAX_H))
        .overflow_y_scroll()
        .py(px(4.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().field))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .flex()
        .flex_col();
    match menu {
        NavMenu::Device => {
            if let Some(device) = &nav.device {
                for row in &device.rows {
                    panel = match row {
                        DeviceRow::Item(item) => panel.child(menu_row(
                            MenuRow {
                                id: format!("present-device-{}", slug(item.choice.device_name())),
                                label: item.label.clone(),
                                selected: item.selected,
                                action: ChromeAction::Nav(NavAction::Device(item.choice)),
                            },
                            Rc::clone(&sink),
                        )),
                        DeviceRow::Separator => panel.child(menu_separator()),
                    };
                }
            }
        }
        NavMenu::Scale => {
            for item in &nav.scale.items {
                panel = panel.child(menu_row(
                    MenuRow {
                        id: format!("present-scale-{}", scale_id(item.scale)),
                        label: item.label.to_owned(),
                        selected: item.selected,
                        action: ChromeAction::Nav(NavAction::Scale(item.scale)),
                    },
                    Rc::clone(&sink),
                ));
            }
        }
    }
    panel
}

/// One row of a menu: a full-width choice, washed when it is the picked one.
fn menu_row(row: MenuRow, sink: Rc<Sink>) -> Stateful<Div> {
    let debug = row.id.clone();
    let action = row.action;
    let mut element = div()
        .id(row.id)
        .debug_selector(move || debug.clone())
        .h(px(24.0))
        .mx(px(4.0))
        .px(px(8.0))
        .rounded_sm()
        .flex()
        .items_center()
        .text_size(px(CHROME_TEXT))
        .text_color(rgb(theme::tokens_now().text))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(row.label)
        .on_click(move |_, _, _| sink(action));
    if row.selected {
        element = element
            .bg(rgb(theme::tokens_now().selected_row))
            .text_color(rgb(theme::tokens_now().accent));
    }
    element
}

/// The line between groups of a menu's rows.
fn menu_separator() -> Div {
    div()
        .h(px(1.0))
        .mx(px(8.0))
        .my(px(4.0))
        .bg(rgb(theme::tokens_now().border))
}

/// A vertical rule inside the navigation pill.
fn separator(height: Pixels) -> Div {
    div()
        .w(px(1.0))
        .h(height)
        .bg(rgb(theme::tokens_now().border))
}

/// A chevron icon, drawn with the window's path builder.
fn chevron_icon(chevron: Chevron, color: u32) -> impl IntoElement {
    let color = Hsla::from(rgb(color));
    canvas(
        |bounds, _window, _app| bounds,
        move |bounds, _prepainted, window, _app| {
            let (x, y) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let (mid_x, mid_y) = (x + w / 2.0, y + h / 2.0);
            let (dx, dy) = (w * 0.16, h * 0.2);
            let mut path = PathBuilder::stroke(px(1.5));
            match chevron {
                Chevron::Left => {
                    path.move_to(point(px(mid_x + dx), px(mid_y - dy)));
                    path.line_to(point(px(mid_x - dx), px(mid_y)));
                    path.line_to(point(px(mid_x + dx), px(mid_y + dy)));
                }
                Chevron::Right => {
                    path.move_to(point(px(mid_x - dx), px(mid_y - dy)));
                    path.line_to(point(px(mid_x + dx), px(mid_y)));
                    path.line_to(point(px(mid_x - dx), px(mid_y + dy)));
                }
                Chevron::Down => {
                    path.move_to(point(px(mid_x - dx), px(mid_y - dy)));
                    path.line_to(point(px(mid_x), px(mid_y + dy)));
                    path.line_to(point(px(mid_x + dx), px(mid_y - dy)));
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .w(px(14.0))
    .h(px(14.0))
}

/// A name as a debug selector: lowercase, spaces as dashes.
fn slug(name: &str) -> String {
    name.to_lowercase().replace(' ', "-")
}

/// A scale's debug selector.
fn scale_id(scale: PresentScale) -> &'static str {
    match scale {
        PresentScale::Fit => "fit",
        PresentScale::FitWidth => "fit-width",
        PresentScale::Fill => "fill",
        PresentScale::Actual => "actual",
    }
}
