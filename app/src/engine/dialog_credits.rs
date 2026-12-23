//! "About Spool": the version, who makes it, and where the third-party notices are.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, FontWeight};
use swiftui_rs::prelude::{HStack, VStack};

use crate::engine::ui;
use crate::theme;

/// The project's page: Help opens it, and the notices are read from it.
pub const PROJECT_URL: &str = "https://github.com/atpugvaraa/Spool";

/// Everyone with a commit on `main`, by GitHub login. Add yourself in your first pull request.
pub const CONTRIBUTORS: &[&str] = &[
    "atpugvaraa",
    "Aryamann002",
    "kavyabansal2611",
    "manankapoor23",
];

/// Whether the dialog is open. Presentation only: never in the document.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CreditsState {
    pub open: bool,
}

impl CreditsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn show(&mut self) {
        self.open = true;
    }

    pub fn hide(&mut self) {
        self.open = false;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }
}

/// The shared state a surface holds for the dialog.
pub type CreditsHandle = Rc<RefCell<CreditsState>>;

/// What a surface hosting the dialog must be able to do.
pub trait CreditsHost: Sized + 'static {
    /// Close the dialog.
    fn close_credits(&mut self, cx: &mut Context<Self>);

    /// Open a link from the dialog. A test can see the URL here.
    fn open_credits_link(&mut self, url: &str, cx: &mut Context<Self>) {
        cx.open_url(url);
    }
}

/// The dialog, or nothing while it is closed.
pub fn credits_dialog<T: CreditsHost>(state: &CreditsHandle, cx: &mut Context<T>) -> AnyElement {
    if !state.borrow().is_open() {
        return div().into_any_element();
    }
    let tokens = theme::tokens_now();
    let mut people = HStack::new().spacing(4.0).overflow_visible();
    for login in CONTRIBUTORS {
        people = people.child(
            ui::glyph(format!("credits-{login}"), *login).on_click(cx.listener(
                move |host, _, _, cx| {
                    host.open_credits_link(&format!("https://github.com/{login}"), cx);
                },
            )),
        );
    }
    div()
        .id("credits-dialog")
        .debug_selector(|| "credits-dialog".to_owned())
        .absolute()
        .left(px(160.0))
        .top(px(80.0))
        .w(px(440.0))
        .p(px(16.0))
        .rounded_md()
        .bg(rgb(tokens.bg))
        .border_1()
        .border_color(rgb(tokens.border))
        .text_xs()
        .text_color(rgb(tokens.text_secondary))
        .child(
            VStack::new()
                .spacing(10.0)
                .stretch()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.0))
                                .child(crate::brand::mark(52.0))
                                .child(crate::brand::wordmark(40.0))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(tokens.text_secondary))
                                        .child(env!("CARGO_PKG_VERSION")),
                                ),
                        )
                        .child(
                            ui::glyph("credits-close", "×")
                                .on_click(cx.listener(|host, _, _, cx| host.close_credits(cx))),
                        ),
                )
                .child(
                    "A design editor for people and AI agents, built by students at \
                     Google Developer Groups, Thapar Institute of Engineering and Technology.",
                )
                .child(people)
                .child(HStack::new().overflow_visible().child(
                    ui::glyph("credits-notices", "Third-party notices").on_click(cx.listener(
                        |host, _, _, cx| {
                            host.open_credits_link(
                                &format!("{PROJECT_URL}/blob/main/THIRD_PARTY_NOTICES.md"),
                                cx,
                            );
                        },
                    )),
                )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, Render, TestAppContext, Window};

    use super::*;

    struct Host {
        state: CreditsHandle,
        opened: Vec<String>,
    }

    impl CreditsHost for Host {
        fn close_credits(&mut self, _: &mut Context<Self>) {
            self.state.borrow_mut().hide();
        }

        fn open_credits_link(&mut self, url: &str, _: &mut Context<Self>) {
            self.opened.push(url.to_owned());
        }
    }

    impl Render for Host {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(credits_dialog(&self.state, cx))
        }
    }

    #[gpui::test]
    fn about_links_its_people_and_notices_and_closes(cx: &mut TestAppContext) {
        let (host, window) = ui::test_window(cx, |_, _| Host {
            state: Rc::new(RefCell::new(CreditsState { open: true })),
            opened: Vec::new(),
        });
        window.run_until_parked();
        for selector in ["credits-Aryamann002", "credits-notices", "credits-close"] {
            let bounds = window.debug_bounds(selector).expect("it is drawn");
            window.simulate_click(bounds.center(), Modifiers::none());
            window.run_until_parked();
        }
        host.read_with(window, |host, _| {
            assert_eq!(
                host.opened,
                [
                    "https://github.com/Aryamann002".to_owned(),
                    format!("{PROJECT_URL}/blob/main/THIRD_PARTY_NOTICES.md"),
                ]
            );
            assert!(!host.state.borrow().is_open());
        });
    }
}
