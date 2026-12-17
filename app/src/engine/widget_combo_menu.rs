//! The searchable drop-down under a field: a header (the search field) that stays in place
//! above a list that scrolls, and an optional footer under it.
//!
//! Ported from figcraft's `ui-egui/src/combo_menu.rs`. egui's popup machinery (side selection,
//! measurement passes, row virtualization) is not here: Spool places menus with
//! `panel_menu`'s `place` and lays the list out for real. What is ported is the shape: the full
//! height offered on every pass (so a list that shrank while open grows back), the header and
//! footer fixed, and only the list scrolling.

use std::ops::Range;

use gpui::{
    div, px, rgb, AnyElement, Div, InteractiveElement, IntoElement, ParentElement, ScrollHandle,
    StatefulInteractiveElement, Styled,
};

use crate::theme;

/// The default width of a menu under a field.
pub const WIDTH: f32 = 240.0;

/// The default tallest a menu is: past it the list scrolls.
pub const HEIGHT: f32 = 320.0;

/// Rows drawn beyond the ones in view, so a scroll between rows does not show a blank edge.
pub const OVERSCAN: usize = 2;

/// A menu under a field: its header, its scrolling list and its footer.
pub struct ComboMenu {
    width: f32,
    height: f32,
    header: Option<AnyElement>,
    footer: Option<AnyElement>,
    scroll: ScrollHandle,
}

impl ComboMenu {
    /// A menu `width` wide.
    pub fn new(width: f32) -> Self {
        Self {
            width,
            height: HEIGHT,
            header: None,
            footer: None,
            scroll: ScrollHandle::new(),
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
            .border_color(rgb(theme::tokens_now().border))
            .bg(rgb(theme::tokens_now().field));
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

    /// Track `scroll` in the list, so its offset outlives one render and the rows are windowed
    /// against where the list actually is. A caller that rebuilds the menu each frame must keep
    /// the handle itself; without one the menu tracks a handle of its own.
    pub fn scroll(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = scroll.clone();
        self
    }

    /// The menu with `count` rows of `row_height`, of which only the ones in view are built:
    /// `render` gets the range of row indices to build, as in figcraft's
    /// `ScrollArea::show_rows`, with [`OVERSCAN`] rows either side of the visible ones. The rows
    /// must each be `row_height` tall; the spacers above and below them keep the list's full
    /// scroll extent.
    pub fn rows(
        self,
        count: usize,
        row_height: f32,
        render: impl Fn(Range<usize>) -> Vec<AnyElement> + 'static,
    ) -> gpui::Stateful<Div> {
        let offset = (-f32::from(self.scroll.offset().y)).max(0.0);
        let measured = f32::from(self.scroll.bounds().size.height);
        // The first pass has no measured box yet: window against the tallest the list can be.
        let viewport = if measured > 0.0 {
            measured
        } else {
            self.height
        };
        let range = visible_rows(count, offset, viewport, row_height, OVERSCAN);

        let mut list = div().flex().flex_col();
        if range.start > 0 {
            list = list.child(div().flex_none().h(px(range.start as f32 * row_height)));
        }
        list = list.children(render(range.clone()));
        if range.end < count {
            list = list.child(
                div()
                    .flex_none()
                    .h(px((count - range.end) as f32 * row_height)),
            );
        }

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
            .border_color(rgb(theme::tokens_now().border))
            .bg(rgb(theme::tokens_now().field));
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
                .track_scroll(&self.scroll)
                .child(list),
        );
        if let Some(footer) = self.footer {
            column = column.child(footer);
        }
        column
    }
}

/// The rows of `total` rows `row_height` tall that a `viewport` tall list at `offset` shows,
/// plus `overscan` rows either side.
///
/// The arithmetic is figcraft's `ScrollArea::show_rows`: the first row that starts inside the
/// viewport and the last that ends inside it, with a row of slack at both ends, clamped to the
/// list. It is total on nonsense input.
fn visible_rows(
    total: usize,
    offset: f32,
    viewport: f32,
    row_height: f32,
    overscan: usize,
) -> Range<usize> {
    if total == 0 || row_height <= 0.0 || viewport <= 0.0 || !offset.is_finite() {
        return 0..0;
    }
    let offset = offset.max(0.0);
    let first = ((offset / row_height).floor().max(0.0) as usize)
        .saturating_sub(overscan)
        .min(total);
    let last = (((offset + viewport) / row_height).ceil().max(0.0) as usize)
        .saturating_add(1)
        .saturating_add(overscan)
        .min(total);
    first..last.max(first)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{
        point, size, Context, Modifiers, Render, ScrollHandle, TestAppContext, VisualTestContext,
        Window,
    };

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

    /// The height of one row in the windowed list test.
    const ROW_H: f32 = 16.0;

    /// A menu over 1,000 windowed rows, recording the range it was asked to draw and the row a
    /// click reached.
    struct RowsHost {
        scroll: ScrollHandle,
        drawn: Rc<Cell<Option<Range<usize>>>>,
        clicked: Rc<Cell<Option<usize>>>,
    }

    impl Render for RowsHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let drawn = Rc::clone(&self.drawn);
            let clicked = Rc::clone(&self.clicked);
            div().w(px(300.0)).h(px(200.0)).child(
                ComboMenu::new(WIDTH)
                    .height(140.0)
                    .scroll(&self.scroll)
                    .rows(1_000, ROW_H, move |range| {
                        drawn.set(Some(range.clone()));
                        range
                            .map(|i| {
                                let clicked = Rc::clone(&clicked);
                                div()
                                    .id(format!("combo-row-{i}"))
                                    .debug_selector({
                                        let selector = format!("combo-row-{i}");
                                        move || selector.clone()
                                    })
                                    .w_full()
                                    .h(px(ROW_H))
                                    .on_click(move |_, _, _| clicked.set(Some(i)))
                                    .into_any_element()
                            })
                            .collect()
                    }),
            )
        }
    }

    /// The debug selector of row `i`.
    fn row_selector(i: usize) -> &'static str {
        Box::leak(format!("combo-row-{i}").into_boxed_str())
    }

    fn draw_rows(window: &mut VisualTestContext, view: &gpui::Entity<RowsHost>) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(200.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    #[gpui::test]
    fn a_long_list_draws_only_the_rows_in_view_and_scrolls_them(cx: &mut TestAppContext) {
        let scroll = ScrollHandle::new();
        let drawn = Rc::new(Cell::new(None));
        let clicked = Rc::new(Cell::new(None));
        let (view, window) = cx.add_window_view(|_, _| RowsHost {
            scroll: scroll.clone(),
            drawn: Rc::clone(&drawn),
            clicked: Rc::clone(&clicked),
        });
        draw_rows(window, &view);

        let first = drawn.take().expect("the menu asks for rows");
        assert!(
            first.len() < 32,
            "only the rows in view are drawn, not all 1,000: {first:?}"
        );
        assert!(first.contains(&0));
        assert!(window.debug_bounds(row_selector(0)).is_some());
        assert!(window.debug_bounds(row_selector(999)).is_none());

        // A row built by the window keeps its id and its click.
        let row = window
            .debug_bounds(row_selector(3))
            .expect("row 3 is in view");
        window.simulate_click(row.center(), Modifiers::none());
        assert_eq!(clicked.get(), Some(3));

        // Scrolling moves the window: the old rows go and the new ones arrive.
        scroll.set_offset(point(px(0.0), px(-500.0 * ROW_H)));
        draw_rows(window, &view);
        let later = drawn.take().expect("the menu asks for rows again");
        assert!(later.len() < 32, "still only the rows in view: {later:?}");
        assert!(
            !later.contains(&0),
            "the first rows scrolled away: {later:?}"
        );
        assert!(
            later.contains(&503),
            "the scrolled-to rows are drawn: {later:?}"
        );
        assert!(window.debug_bounds(row_selector(0)).is_none());
        assert!(window.debug_bounds(row_selector(503)).is_some());
    }
}
