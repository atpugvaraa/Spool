use anyhow::{Result, bail};
use gpui::{App, Empty, IntoElement, Window};

pub enum Page {}

impl Page {
    pub fn new(_: &str, _: &mut Window, _: &mut App) -> Result<Self> {
        bail!("web pages are not supported on this platform yet")
    }

    pub fn load(&self, _: &str) -> Result<()> {
        match *self {}
    }

    pub fn reload(&self) -> Result<()> {
        match *self {}
    }

    pub fn url(&self) -> Result<String> {
        match *self {}
    }

    pub fn element(&self) -> impl IntoElement + use<> {
        Empty
    }
}
