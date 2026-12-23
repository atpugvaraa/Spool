//! Web pages inside a GPUI window.
//!
//! [`WebView`] shows one page with the platform's own web engine, through `wry`. It is a GPUI
//! view: keep it in an `Entity` and use it as a child, and it fills the space it is given.
//!
//! - **macOS:** the page is a GPUI [`NativeView`](gpui::NativeView), so menus and dialogs
//!   painted after it cover it, and keys it does not use reach the app's key bindings.
//! - **Windows:** the page is a child window placed over the view, so it covers any GPUI
//!   content that overlaps it.
//! - **Linux:** [`WebView::new`] returns an error.
//!
//! Pages keep their sign-ins between runs, in the platform's usual place for the app.

use anyhow::{Result, ensure};
use gpui::{App, Context, IntoElement, Render, Window};

#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", windows)))]
#[path = "unsupported.rs"]
mod platform;

pub struct WebView(platform::Page);

impl WebView {
    /// Opens `url`, which must be `https`, in a new web view belonging to `window`.
    pub fn new(url: &str, window: &mut Window, cx: &mut App) -> Result<Self> {
        ensure!(is_web_page(url), "only https pages can be opened: {url}");
        Ok(Self(platform::Page::new(url, window, cx)?))
    }

    /// Goes to another `https` page.
    pub fn load(&self, url: &str) -> Result<()> {
        ensure!(is_web_page(url), "only https pages can be opened: {url}");
        self.0.load(url)
    }

    pub fn reload(&self) -> Result<()> {
        self.0.reload()
    }

    /// The address the page is at now.
    pub fn url(&self) -> Result<String> {
        self.0.url()
    }
}

impl Render for WebView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.element()
    }
}

fn scheme(url: &str) -> String {
    url.split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn is_web_page(url: &str) -> bool {
    scheme(url) == "https"
}

/// Where a page may go by itself. Frames also use `about`, `blob` and `data`; anything else, such
/// as `file` or another app's scheme, would let a page reach outside the web.
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
fn may_navigate(url: &str) -> bool {
    matches!(scheme(url).as_str(), "https" | "about" | "blob" | "data")
}

/// What both platforms ask of `wry`.
#[cfg(any(target_os = "macos", windows))]
fn builder(url: &str) -> wry::WebViewBuilder<'static> {
    wry::WebViewBuilder::new()
        .with_url(url)
        .with_navigation_handler(|url| may_navigate(&url))
        // Sign-in pages often open in a window of their own.
        .with_new_window_req_handler(|url, _| {
            if may_navigate(&url) {
                wry::NewWindowResponse::Allow
            } else {
                wry::NewWindowResponse::Deny
            }
        })
}

#[cfg(test)]
mod tests {
    use super::{is_web_page, may_navigate};

    #[test]
    fn only_https_pages_can_be_opened() {
        assert!(is_web_page("https://chatgpt.com/"));
        assert!(is_web_page("HTTPS://chatgpt.com/"));
        for url in [
            "http://chatgpt.com/",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "chatgpt.com",
            "",
        ] {
            assert!(!is_web_page(url), "{url}");
        }
    }

    #[test]
    fn a_page_cannot_leave_the_web() {
        for url in [
            "https://chatgpt.com/",
            "about:blank",
            "about:srcdoc",
            "blob:https://chatgpt.com/1",
            "data:text/html,hi",
        ] {
            assert!(may_navigate(url), "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "FILE:///etc/passwd",
            "http://example.com/",
            "itms-apps://x",
            "",
        ] {
            assert!(!may_navigate(url), "{url}");
        }
    }
}
