//! The Preferences window: what the app looks like and how it remembers it.
//!
//! Ported from figcraft's preferences surface, the part Spool has: the
//! appearance. The light and dark palettes are both ported, and the choice is
//! runtime state ([`theme::set_appearance`]), so picking one repaints every
//! surface that reads [`theme::tokens_now`]. The rest of figcraft's preferences
//! (the theme files, the scale, the agents) wait on their own surfaces.

use gpui::{div, prelude::*, px, rgb, AnyElement, Context, Div, FontWeight, Stateful};

use crate::theme::{self, Appearance};

/// What the Preferences window asks its surface to do.
pub trait PreferencesHost: Sized + 'static {
    /// Close it.
    fn close_preferences(&mut self, cx: &mut Context<Self>);
    /// Open the updates window.
    fn open_updates(&mut self, cx: &mut Context<Self>);
}

/// One choice: a word, lit when it is the current one, running `on_click`.
fn choice<T: PreferencesHost>(
    id: &'static str,
    label: &'static str,
    on: bool,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .h(px(22.0))
        .px(px(8.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_xs()
        .text_color(rgb(if on {
            theme::tokens_now().accent
        } else {
            theme::tokens_now().text_secondary
        }))
        .bg(rgb(if on {
            theme::tokens_now().selected_row
        } else {
            theme::tokens_now().field
        }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
        .child(label)
        .on_click(cx.listener(move |host, _, _, cx| on_click(host, cx)))
}

/// The Preferences window: the appearance, and the way to close it.
pub fn preferences_dialog<T: PreferencesHost>(cx: &mut Context<T>) -> AnyElement {
    let current = theme::appearance();
    let mut card = div()
        .id("preferences-dialog")
        .debug_selector(|| "preferences-dialog".to_owned())
        .absolute()
        .left(px(300.0))
        .top(px(120.0))
        .w(px(340.0))
        .flex()
        .flex_col()
        .gap_2()
        .p(px(12.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border));
    card = card.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::tokens_now().text))
                    .child("Preferences"),
            )
            .child(choice(
                "preferences-close",
                "Close",
                false,
                |host, cx| host.close_preferences(cx),
                cx,
            )),
    );
    card = card.child(
        div()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child("Appearance"),
    );
    let mut appearances = swiftui_rs::prelude::HStack::new().spacing(4.0);
    for (appearance, label, id) in [
        (Appearance::Light, "Light", "preferences-light"),
        (Appearance::Dark, "Dark", "preferences-dark"),
    ] {
        appearances = appearances.child(choice(
            id,
            label,
            current == appearance,
            move |_host, cx| {
                theme::set_appearance(appearance);
                cx.notify();
            },
            cx,
        ));
    }
    card = card.child(appearances);
    // The updates surface's shell: the version, and a check that waits on
    // Spool's own backend (not craft-update, which the project decided against).
    card = card.child(
        div()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child("Updates"),
    );
    card = card.child(
        swiftui_rs::prelude::HStack::new()
            .spacing(8.0)
            .overflow_visible()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .child(format!("Spool {}", env!("CARGO_PKG_VERSION"))),
            )
            .child(choice(
                "preferences-check-updates",
                "Check for updates…",
                false,
                |host, cx| host.open_updates(cx),
                cx,
            )),
    );
    card.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::{
        point, size, Context, Entity, Modifiers, Render, TestAppContext, VisualTestContext, Window,
    };
    use std::cell::Cell;
    use std::rc::Rc;

    struct Host {
        closed: Rc<Cell<usize>>,
    }

    impl PreferencesHost for Host {
        fn close_preferences(&mut self, _cx: &mut Context<Self>) {
            self.closed.set(self.closed.get() + 1);
        }

        fn open_updates(&mut self, _cx: &mut Context<Self>) {}
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            preferences_dialog(cx)
        }
    }

    fn draw(view: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(800.0), px(600.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    #[gpui::test]
    fn the_appearance_is_chosen_and_the_window_closes(cx: &mut TestAppContext) {
        let before = theme::appearance();
        let closed = Rc::new(Cell::new(0));
        let (view, window) = crate::engine::ui::test_window(cx, |_, _| Host {
            closed: Rc::clone(&closed),
        });
        draw(&view, window);

        let light = window
            .debug_bounds("preferences-light")
            .expect("the light choice draws");
        window.simulate_click(light.center(), Modifiers::none());
        window.run_until_parked();
        assert_eq!(theme::appearance(), Appearance::Light, "the click switches");

        assert!(
            window.debug_bounds("preferences-check-updates").is_some(),
            "the updates surface's shell draws"
        );
        let close = window
            .debug_bounds("preferences-close")
            .expect("the close button draws");
        window.simulate_click(close.center(), Modifiers::none());
        window.run_until_parked();
        assert_eq!(closed.get(), 1, "the host is asked to close it");
        theme::set_appearance(before);
    }
}
