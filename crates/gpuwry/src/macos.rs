use std::ptr::NonNull;

use anyhow::Result;
use gpui::{App, IntoElement, NativeView, Window};
use wry::WebViewExtMacOS;

pub struct Page {
    // Dropped before `web`, so GPUI lets go of the page's view while the view is still alive.
    view: NativeView,
    web: wry::WebView,
}

impl Page {
    pub fn new(url: &str, window: &mut Window, cx: &mut App) -> Result<Self> {
        let web = crate::builder(url).build_as_child(window)?;
        let view = web.webview();
        // `wry` has just added the view to the window. GPUI needs to add it itself, so that it
        // can draw above the page.
        view.removeFromSuperview();
        // SAFETY: `view` is a live WKWebView, which is an NSView, and the line above took it out
        // of the only hierarchy it was in. Nothing here moves, hides or resizes it afterwards:
        // `wry` does that only when asked, and `Page` never asks.
        let view = unsafe { NativeView::new(NonNull::from(&*view).cast(), window, cx) }?;
        Ok(Self { view, web })
    }

    pub fn load(&self, url: &str) -> Result<()> {
        Ok(self.web.load_url(url)?)
    }

    pub fn reload(&self) -> Result<()> {
        Ok(self.web.reload()?)
    }

    pub fn url(&self) -> Result<String> {
        Ok(self.web.url()?)
    }

    pub fn element(&self) -> impl IntoElement + use<> {
        self.view.clone()
    }
}
