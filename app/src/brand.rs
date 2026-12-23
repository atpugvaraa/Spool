//! Spool's marks: the spool on its side with the GDG colours wound on it, and the hand-drawn
//! wordmark. The artwork is in `app/resources/brand/`; the app icon is `app/resources/icon-1024.png`.

use std::sync::{Arc, LazyLock};

use gpui::{img, prelude::*, px, Image, ImageFormat, Img};

use crate::theme;

type Picture = LazyLock<Arc<Image>>;

macro_rules! picture {
    ($file:literal) => {
        LazyLock::new(|| {
            let bytes = include_bytes!(concat!("../resources/brand/", $file));
            Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec()))
        })
    };
}

static MARK: Picture = picture!("spool-mark.png");
static TILE: Picture = picture!("../icon-small.png");
static ON_LIGHT: Picture = picture!("wordmark-light.png");
static ON_DARK: Picture = picture!("wordmark-dark.png");

/// The spool without its thread, `size` points square. Cream does not show on white, so on light
/// panels it sits on the icon's tile.
pub fn mark(size: f32) -> Img {
    let picture = if theme::tokens_now().dark {
        &MARK
    } else {
        &TILE
    };
    img(Arc::clone(picture)).size(px(size)).flex_none()
}

/// The wordmark, `height` points high, in the ink of the current appearance.
pub fn wordmark(height: f32) -> Img {
    let picture = if theme::tokens_now().dark {
        &ON_DARK
    } else {
        &ON_LIGHT
    };
    // The artwork is 380 by 162.
    img(Arc::clone(picture))
        .h(px(height))
        .w(px(height * 380.0 / 162.0))
        .flex_none()
}
