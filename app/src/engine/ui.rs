//! Shared controls on gpui-component (docs/09-ui-adoption-plan.md, Phase D).
//!
//! A control that more than one surface draws lives here once, built on a prebuilt component,
//! instead of as a private copy in each surface. Its colours come from Spool's palette through
//! [`crate::theme::sync_components`].

use gpui::{px, InteractiveElement, SharedString, Styled};
use gpui_component::button::{Button, ButtonVariants};
use gpui_component::checkbox::Checkbox;
use gpui_component::{Disableable, Sizable};

/// How loudly a button asks to be pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// A secondary action.
    Quiet,
    /// The surface's main action.
    Primary,
}

/// A 22 px push button. `id` is also its debug selector, the name the window tests click it by.
///
/// The caller attaches `on_click` only when the button is enabled: gpui-component keeps a
/// disabled button's click handler wired, and a disabled button must do nothing.
pub fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    tone: Tone,
    enabled: bool,
) -> Button {
    let id = id.into();
    let selector = id.clone();
    let button = Button::new(id)
        .label(label)
        .small()
        .h(px(22.0))
        .text_xs()
        .disabled(!enabled)
        .debug_selector(move || selector.to_string());
    match tone {
        Tone::Quiet => button.secondary(),
        Tone::Primary => button.primary(),
    }
}

/// A 12 px checkbox with its label. `state` is `None` when a selection disagrees: the box
/// draws as mixed, and a click turns it on. `id` is also its debug selector.
///
/// The caller attaches `on_click`, which receives the state the click asks for.
pub fn checkbox(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    state: Option<bool>,
) -> Checkbox {
    unlabelled_checkbox(id, state).label(label.into())
}

/// [`checkbox`] without a label, for a caller that draws its own beside the box as a child.
pub fn unlabelled_checkbox(id: impl Into<SharedString>, state: Option<bool>) -> Checkbox {
    let id = id.into();
    let selector = id.clone();
    Checkbox::new(id)
        .xsmall()
        .checked(state == Some(true))
        .indeterminate(state.is_none())
        .debug_selector(move || selector.to_string())
}

/// Install the prebuilt components' globals once per app: their theme, root and key contexts.
/// The app runs it from `lifecycle::install`; test windows run it through [`test_window`].
pub fn init(cx: &mut gpui::App) {
    if !cx.has_global::<gpui_component::theme::Theme>() {
        gpui_component::init(cx);
    }
}

/// `TestAppContext::add_window_view` for a view that may draw prebuilt components: the
/// components' globals are installed first, as the app installs them before its window opens.
#[cfg(test)]
pub fn test_window<V: gpui::Render + 'static>(
    cx: &mut gpui::TestAppContext,
    build: impl FnOnce(&mut gpui::Window, &mut gpui::Context<V>) -> V,
) -> (gpui::Entity<V>, &mut gpui::VisualTestContext) {
    cx.update(init);
    cx.add_window_view(build)
}
