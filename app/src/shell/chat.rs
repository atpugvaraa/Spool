//! The chat panel: ChatGPT, Gemini and Z.ai beside the canvas, each in its own web page.
//!
//! The person signs in and chats in the page itself. Spool only shows it: nothing here reads
//! the page, types into it or sends it anything about the open file.

use gpui::prelude::*;
use gpui::{div, px, rgb, Context, Entity, SharedString, Window};
use gpuwry::WebView;

use super::AppShell;
use crate::engine::icons::{icon, Icon};
use crate::theme;

const CHATS: [(&str, &str); 3] = [
    ("ChatGPT", "https://chatgpt.com/"),
    ("Gemini", "https://gemini.google.com/app"),
    ("Z.ai", "https://chat.z.ai/"),
];

const WIDTH: f32 = 420.0;

#[derive(Default)]
pub(super) struct Chat {
    open: bool,
    /// Which of [`CHATS`] is shown.
    shown: usize,
    /// Each chat's page, from the first time it is shown, so switching keeps the conversation.
    pages: [Option<Result<Entity<WebView>, SharedString>>; CHATS.len()],
}

impl Chat {
    /// The room the panel takes in a window `avail` points wide.
    pub(super) fn width(&self, avail: f32) -> f32 {
        if self.open {
            WIDTH.min(avail / 2.0)
        } else {
            0.0
        }
    }
}

fn open_page(
    url: &str,
    window: &mut Window,
    cx: &mut Context<AppShell>,
) -> Result<Entity<WebView>, SharedString> {
    // A test's window has no platform window to hold a page.
    if cfg!(test) {
        return Err("Web pages are not opened in tests".into());
    }
    WebView::new(url, window, cx)
        .map(|page| cx.new(|_| page))
        .map_err(|error| format!("This chat could not be opened: {error}").into())
}

impl AppShell {
    fn show_chat(&mut self, chat: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.chat.shown = chat;
        if !matches!(self.chat.pages[chat], Some(Ok(_))) {
            self.chat.pages[chat] = Some(open_page(CHATS[chat].1, window, cx));
        }
        cx.notify();
    }

    /// The tab bar's button that opens and closes the panel.
    pub(super) fn chat_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::tokens_now();
        div()
            .id("chat-button")
            .debug_selector(|| "chat-button".to_owned())
            .role(gpui::Role::Button)
            .aria_label("AI chats")
            .aria_expanded(self.chat.open)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(32.0))
            .rounded(px(5.0))
            .when(self.chat.open, |button| button.bg(rgb(t.tab_active)))
            .hover(|style| style.bg(rgb(t.hover)))
            .on_click(cx.listener(|this, _, window, cx| {
                this.chat.open = !this.chat.open;
                if this.chat.open {
                    this.show_chat(this.chat.shown, window, cx);
                }
                cx.notify();
            }))
            .child(icon(Icon::Comment, 20.0, rgb(t.icon).into()))
    }

    pub(super) fn chat_panel(&self, width: f32, cx: &mut Context<Self>) -> Option<gpui::Div> {
        if !self.chat.open {
            return None;
        }
        let t = theme::tokens_now();
        let names = CHATS.iter().enumerate().map(|(chat, (name, _))| {
            let shown = chat == self.chat.shown;
            div()
                .id(*name)
                .debug_selector(move || format!("chat-{chat}"))
                .role(gpui::Role::Tab)
                .aria_label(*name)
                .aria_selected(shown)
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(5.0))
                .text_sm()
                .text_color(rgb(if shown { t.text } else { t.text_secondary }))
                .when(shown, |tab| tab.bg(rgb(t.field)))
                .hover(|style| style.bg(rgb(t.hover)))
                .on_click(cx.listener(move |this, _, window, cx| this.show_chat(chat, window, cx)))
                .child(*name)
        });
        let page = match &self.chat.pages[self.chat.shown] {
            Some(Ok(page)) => page.clone().into_any_element(),
            Some(Err(error)) => div()
                .debug_selector(|| "chat-error".to_owned())
                .p(px(16.0))
                .text_sm()
                .text_color(rgb(t.text_secondary))
                .child(error.clone())
                .into_any_element(),
            None => div().into_any_element(),
        };
        Some(
            div()
                .debug_selector(|| "chat-panel".to_owned())
                .flex()
                .flex_col()
                .flex_none()
                .w(px(width))
                .h_full()
                .bg(rgb(t.panel))
                .border_l_1()
                .border_color(rgb(t.border))
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap_1()
                        .h(px(40.0))
                        .px(px(8.0))
                        .border_b_1()
                        .border_color(rgb(t.border))
                        .children(names),
                )
                .child(div().flex_1().min_h_0().child(page)),
        )
    }
}
