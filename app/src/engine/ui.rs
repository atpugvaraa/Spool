//! Shared controls on gpui-component (docs/09-ui-adoption-plan.md, Phase D).
//!
//! A control that more than one surface draws lives here once, built on a prebuilt component,
//! instead of as a private copy in each surface. Its colours come from Spool's palette through
//! [`crate::theme::sync_components`].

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
