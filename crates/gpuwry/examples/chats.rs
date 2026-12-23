//! ChatGPT, Gemini and Z.ai in one GPUI window: `cargo run -p gpuwry --example chats`.
//!
//! The menu opens over the page, which shows that GPUI can draw above it.

use gpui::{
    App, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, WindowOptions,
    deferred, div, prelude::*, px, rgb,
};
use gpuwry::WebView;

const CHATS: [(&str, &str); 3] = [
    ("ChatGPT", "https://chatgpt.com/"),
    ("Gemini", "https://gemini.google.com/app"),
    ("Z.ai", "https://chat.z.ai/"),
];

struct Chats {
    page: Entity<WebView>,
    chat: usize,
    menu: bool,
}

impl Render for Chats {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let menu = self.menu.then(|| {
            deferred(
                div()
                    .absolute()
                    .top(px(40.))
                    .left(px(90.))
                    .w(px(200.))
                    .p_2()
                    .rounded_md()
                    .occlude()
                    .bg(rgb(0x333333))
                    .children(CHATS.iter().enumerate().map(|(i, (name, url))| {
                        div()
                            .id(i)
                            .p_2()
                            .child(*name)
                            .when(i == self.chat, |row| row.bg(rgb(0x555555)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(error) = this.page.read(cx).load(url) {
                                    eprintln!("{error}");
                                }
                                this.chat = i;
                                this.menu = false;
                                cx.notify();
                            }))
                    })),
            )
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x1e1e1e))
            .text_color(rgb(0xffffff))
            .child(
                div()
                    .id("open")
                    .h(px(36.))
                    .pl(px(90.))
                    .pt_2()
                    .child(format!("{} ▾", CHATS[self.chat].0))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = !this.menu;
                        cx.notify();
                    })),
            )
            .child(div().flex_1().child(self.page.clone()))
            .children(menu)
    }
}

fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        let open = cx.open_window(WindowOptions::default(), |window, cx| {
            let page = WebView::new(CHATS[0].1, window, cx).expect("the page opens");
            let page = cx.new(|_| page);
            cx.new(|_| Chats {
                page,
                chat: 0,
                menu: false,
            })
        });
        cx.spawn(async move |_| open.await.expect("the window opens"))
            .detach();
        cx.activate(true);
    });
}
