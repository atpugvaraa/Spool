use std::rc::Rc;

use anyhow::Result;
use gpui::{App, IntoElement, Styled, Window, canvas};
use wry::{
    Rect,
    dpi::{LogicalPosition, LogicalSize},
};

pub struct Page(Rc<wry::WebView>);

impl Page {
    pub fn new(url: &str, window: &mut Window, _: &mut App) -> Result<Self> {
        Ok(Self(Rc::new(crate::builder(url).build_as_child(window)?)))
    }

    pub fn load(&self, url: &str) -> Result<()> {
        Ok(self.0.load_url(url)?)
    }

    pub fn reload(&self) -> Result<()> {
        Ok(self.0.reload()?)
    }

    pub fn url(&self) -> Result<String> {
        Ok(self.0.url()?)
    }

    pub fn element(&self) -> impl IntoElement + use<> {
        let web = self.0.clone();
        canvas(
            move |bounds, _, _| {
                let (x, y): (f64, f64) = (bounds.origin.x.into(), bounds.origin.y.into());
                let (w, h): (f64, f64) = (bounds.size.width.into(), bounds.size.height.into());
                let placed = web.set_bounds(Rect {
                    position: LogicalPosition::new(x, y).into(),
                    size: LogicalSize::new(w, h).into(),
                });
                if let Err(error) = placed {
                    eprintln!("gpuwry: could not place the page: {error}");
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}
