//! The searchable drop-down under a field: a header (the search field) that stays in place
//! above a list that scrolls, and an optional footer under it.
//!
//! Ported from figcraft's `ui-egui/src/combo_menu.rs`. egui's popup machinery (side selection,
//! measurement passes, row virtualization) is not here: Spool places menus with
//! `panel_menu`'s `place` and lays the list out for real. What is ported is the shape: the full
//! height offered on every pass (so a list that shrank while open grows back), the header and
//! footer fixed, and only the list scrolling.

use gpui::{
    div, px, rgb, AnyElement, Div, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled,
};

use crate::theme;

/// The default width of a menu under a field.
pub const WIDTH: f32 = 240.0;

/// The default tallest a menu is: past it the list scrolls.
pub const HEIGHT: f32 = 320.0;

/// A menu under a field: its header, its scrolling list and its footer.
pub struct ComboMenu {
    width: f32,
    height: f32,
    header: Option<AnyElement>,
    footer: Option<AnyElement>,
}

impl ComboMenu {
    /// A menu `width` wide.
    pub fn new(width: f32) -> Self {
        Self {
            width,
            height: HEIGHT,
            header: None,
            footer: None,
        }
    }

    /// At most `height` tall.
    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    /// `header` (a search field) at the top, staying in place while the list scrolls.
    pub fn header(mut self, header: impl IntoElement) -> Self {
        self.header = Some(header.into_any_element());
        self
    }

    /// `footer` (commands) under the list, staying in place too.
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    /// The menu with `list` as its scrolling contents: give it rows, not a scroll area of
    /// its own.
    pub fn element(self, list: impl IntoElement) -> gpui::Stateful<Div> {
        let mut column = div()
            .id("combo-menu")
            .debug_selector(|| "combo-menu".to_owned())
            .flex()
            .flex_col()
            .w(px(self.width))
            .max_h(px(self.height))
            .gap_1()
            .p(px(6.0))
            .rounded_md()
            .border_1()
            .border_color(rgb(theme::BORDER))
            .bg(rgb(theme::SURFACE_RAISED));
        if let Some(header) = self.header {
            column = column.child(header);
        }
        column = column.child(
            div()
                .id("combo-menu-list")
                .debug_selector(|| "combo-menu-list".to_owned())
                .flex()
                .flex_col()
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .child(list),
        );
        if let Some(footer) = self.footer {
            column = column.child(footer);
        }
        column
    }
}

#[cfg(test)]
mod tests {
    use gpui::{point, size, Context, Render, TestAppContext, Window};

    use super::*;

    struct Host;

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(300.0)).h(px(200.0)).child(
                ComboMenu::new(WIDTH)
                    .height(140.0)
                    .header(
                        div()
                            .id("menu-header")
                            .debug_selector(|| "menu-header".to_owned())
                            .h(px(24.0)),
                    )
                    .footer(
                        div()
                            .id("menu-footer")
                            .debug_selector(|| "menu-footer".to_owned())
                            .h(px(20.0)),
                    )
                    .element(
                        div()
                            .flex()
                            .flex_col()
                            .children((0..50).map(|i| div().h(px(16.0)).child(format!("row {i}")))),
                    ),
            )
        }
    }

    #[gpui::test]
    fn the_menu_keeps_its_header_and_footer_and_scrolls_its_list(cx: &mut TestAppContext) {
        let (view, window) = cx.add_window_view(|_, _| Host);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(200.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        let header = window
            .debug_bounds("menu-header")
            .expect("the header draws");
        let list = window
            .debug_bounds("combo-menu-list")
            .expect("the list draws");
        let footer = window
            .debug_bounds("menu-footer")
            .expect("the footer draws");
        assert!(
            header.bottom() <= list.top() && list.bottom() <= footer.top(),
            "the header is above the list and the footer under it: {header:?} {list:?} {footer:?}"
        );
        assert!(
            f32::from(list.size.height) < 50.0 * 16.0,
            "the long list is cut to the menu's height and scrolls: {list:?}"
        );
    }
}
