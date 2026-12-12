//! Font preview: text drawn in its own font by the engine, as images for the
//! panels -- family names in the font picker, styles in the style browser.
//!
//! Ported from figcraft's `ui-egui/src/widgets/font_preview.rs`, which is the
//! specification: the same cache key over the typography that shows, the same
//! family checks, the same one-line render (at most 400 x 60 points) and the
//! same clipping when a preview is painted -- from the middle vertically,
//! from the start horizontally. Previews render lazily (a few per frame:
//! callers pass a budget) and are cached for the session.
//!
//! # The ink is part of the picture
//!
//! egui paints a white texture and tints it at draw time. GPUI paints an
//! image as it is, with no tint, so the text colour is baked into the
//! rendered image and into the cache key: a preview belongs to one (style,
//! text, scale, ink). Asking for another colour asks for another image.

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use figcraft_doc::color::{Color, Paint};
use figcraft_doc::{Document, Node, NodeKind, TextData, TextStyle};
use gpui::{point, px, size, Bounds, Corners, Pixels, Point, RenderImage, Size, Window};

// ═══════════════════════════════════════════════════════════════════════════
// The measurements
// ═══════════════════════════════════════════════════════════════════════════

/// Most previews kept before the cache starts over.
pub const MAX: usize = 2000;

/// The widest a preview renders, in points: longer text is cut off.
pub const MAX_W: f32 = 400.0;

/// The tallest a preview renders, in points: taller text is cut off.
pub const MAX_H: f32 = 60.0;

// ═══════════════════════════════════════════════════════════════════════════
// The cache
// ═══════════════════════════════════════════════════════════════════════════

/// The session's previews, by [`key`]: each is the rendered image, or `None`
/// when it could not be drawn (so a missing font is not retried every frame).
pub type FontPreviewCache = Rc<RefCell<HashMap<u64, Option<Arc<RenderImage>>>>>;

/// What a preview looks like: the typography that shows, the text, the
/// screen's scale, and the ink the text is drawn in.
///
/// The ink is in the key because GPUI cannot tint an image at draw time: a
/// preview rendered in one colour is not the preview of another.
fn key(style: &TextStyle, text: &str, scale: f32, ink: u32) -> u64 {
    let mut h = DefaultHasher::new();
    (
        &style.font_family,
        &style.font_style,
        style.font_size.to_bits(),
        text,
        scale.to_bits(),
        ink,
    )
        .hash(&mut h);
    (
        style.line_height.label(),
        style.letter_spacing.label(),
        style.decoration as u8,
        style.case as u8,
    )
        .hash(&mut h);
    for (k, v) in &style.variations {
        (k, v.to_bits()).hash(&mut h);
    }
    h.finish()
}

/// Keep `image` under `k`, starting the cache over once it is full.
fn store(cache: &FontPreviewCache, k: u64, image: Option<Arc<RenderImage>>) {
    let mut map = cache.borrow_mut();
    if map.len() >= MAX {
        map.clear();
    }
    map.insert(k, image);
}

/// `text` in `style` (one line, at most 400 x 60 points) as an image, or
/// `None` when it can't be drawn: no such font, or `budget` previews were
/// already rendered this frame.
///
/// A cached preview costs no budget. A refused one asks the caller for
/// another frame (`Window::refresh`), the way the reference asks egui for a
/// repaint: the previews past the budget render on the next one.
pub fn texture(
    cache: &FontPreviewCache,
    style: &TextStyle,
    text: &str,
    scale: f32,
    ink: u32,
    budget: &mut usize,
) -> Option<Arc<RenderImage>> {
    let k = key(style, text, scale, ink);
    if let Some(tex) = cache.borrow().get(&k) {
        return tex.clone();
    }
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    let tex = render(style, text, f64::from(scale), ink);
    store(cache, k, tex.clone());
    tex
}

/// A family's name in its own regular style, or `None` when the family does
/// not draw itself: a font known only by the browser's name, a symbol font,
/// or one that resolves to another family.
pub fn family(
    cache: &FontPreviewCache,
    family: &str,
    size: f64,
    scale: f32,
    ink: u32,
    budget: &mut usize,
) -> Option<Arc<RenderImage>> {
    // A font on this computer that the browser named is read when text uses
    // it, not to preview it.
    if figcraft_text::local_only(family) {
        return None;
    }
    let styles = figcraft_text::family_styles(family);
    let style = styles
        .iter()
        .find(|s| s.eq_ignore_ascii_case("Regular"))
        .or(styles.first())?
        .clone();
    let face = figcraft_text::find_face(family, &style)?;
    if !face.family.eq_ignore_ascii_case(family)
        || !family.chars().all(|c| c == ' ' || face.has_char(c))
    {
        return None;
    }
    let st = TextStyle {
        font_family: family.to_string(),
        font_style: style,
        font_size: size,
        ..TextStyle::default()
    };
    texture(cache, &st, family, scale, ink, budget)
}

/// Render one preview: a one-node document laid out by the text engine and
/// rasterised by the renderer, then converted for GPUI.
fn render(style: &TextStyle, text: &str, scale: f64, ink: u32) -> Option<Arc<RenderImage>> {
    let mut doc = Document::new("preview");
    let page = doc.first_page()?;
    let id = doc.alloc_id();
    let mut td = TextData::new(text);
    td.style = TextStyle {
        fills: None,
        link: None,
        style_id: None,
        ..style.clone()
    };
    let mut n = Node::new(id, NodeKind::Text(td.into()), "preview", 1.0, 1.0);
    n.fills = vec![Paint::solid(ink_color(ink))];
    let (w, h) = figcraft_text::auto_size(&n)?;
    n.width = w.min(f64::from(MAX_W));
    n.height = h.min(f64::from(MAX_H));
    doc.insert(n, page, None).ok()?;
    let pix = figcraft_render::render_node(&doc, id, scale.clamp(1.0, 3.0))?;
    crate::canvas_render::to_render_image(&pix)
}

/// The engine colour of an ink, `0xRRGGBB`.
fn ink_color(ink: u32) -> Color {
    Color::from_rgba8((ink >> 16) as u8, (ink >> 8) as u8, ink as u8, 255)
}

// ═══════════════════════════════════════════════════════════════════════════
// The placement
// ═══════════════════════════════════════════════════════════════════════════

/// Where a preview goes and what of it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// The whole image: its left edge at the anchor, centred on it vertically.
    pub image: Bounds<Pixels>,
    /// What shows of it: at most `max_w` x `max_h` points, from the left and
    /// the middle.
    pub clip: Bounds<Pixels>,
    /// The size of the shown part.
    pub shown: Size<Pixels>,
}

/// Place `whole` with its left edge at `left_center`'s x and its middle on
/// its y, showing at most `max_w` x `max_h` points of it.
///
/// The clip is the whole rule: from the middle vertically (a tall line height
/// keeps the middle of the text), from the start horizontally (text reads
/// from its left edge). A max that is zero or negative shows nothing.
pub fn placement(
    whole: Size<Pixels>,
    left_center: Point<Pixels>,
    max_w: f32,
    max_h: f32,
) -> Placement {
    // No room on either axis shows nothing at all: a zero-width preview
    // with its full height would still be a box the caller lays out.
    let shown = if max_w <= 0.0 || max_h <= 0.0 {
        size(px(0.0), px(0.0))
    } else {
        size(
            px(f32::from(whole.width).min(max_w)),
            px(f32::from(whole.height).min(max_h)),
        )
    };
    let image = Bounds::new(
        point(left_center.x, left_center.y - whole.height * 0.5),
        whole,
    );
    let clip = Bounds::new(
        point(left_center.x, left_center.y - shown.height * 0.5),
        shown,
    );
    Placement { image, clip, shown }
}

/// Paint a preview image with its left edge at `left_center`'s x, centred on
/// its y, clipped to `max_w` x `max_h` points; returns the painted width.
///
/// The image was rendered at `scale` device pixels per point (the scale in
/// [`texture`]'s key), so its point size is its device size divided by the
/// window's scale factor. The colour is already in the image; see the module
/// docs.
pub fn paint(
    window: &mut Window,
    image: &Arc<RenderImage>,
    left_center: Point<Pixels>,
    max_w: f32,
    max_h: f32,
) -> Pixels {
    let scale = window.scale_factor().max(0.5);
    let device = image.size(0);
    let whole = size(
        px(device.width.0.max(0) as f32 / scale),
        px(device.height.0.max(0) as f32 / scale),
    );
    let placed = placement(whole, left_center, max_w, max_h);
    let _ = window.paint_image(
        placed.clip,
        placed.image,
        Corners::all(px(0.0)),
        Arc::clone(image),
        0,
        false,
    );
    placed.shown.width
}

// ═══════════════════════════════════════════════════════════════════════════
// The tests
// ═══════════════════════════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::text::{LetterSpacing, LineHeight, TextCase, TextDecoration};
    use std::cell::Cell;

    use gpui::{
        canvas, div, AppContext, Context, IntoElement, ParentElement, Render, Styled,
        TestAppContext, Window,
    };
    use image::{Frame, RgbaImage};

    // ─── the key ─────────────────────────────────────────────────────────

    /// A style with something set in every field the key hashes.
    fn style() -> TextStyle {
        TextStyle {
            font_family: "Inter".to_owned(),
            font_style: "Regular".to_owned(),
            font_size: 14.0,
            ..TextStyle::default()
        }
    }

    #[test]
    fn the_key_changes_with_every_input_it_is_made_of() {
        let base = style();
        let k = key(&base, "Aa", 2.0, 0xffffff);
        assert_eq!(k, key(&base, "Aa", 2.0, 0xffffff), "the same input");

        let changes: [(&str, fn(&mut TextStyle)); 8] = [
            ("family", |s| s.font_family = "Mono".to_owned()),
            ("style", |s| s.font_style = "Bold".to_owned()),
            ("size", |s| s.font_size = 18.0),
            ("line height", |s| s.line_height = LineHeight::Percent(150.0)),
            ("letter spacing", |s| {
                s.letter_spacing = LetterSpacing::Pixels(1.0)
            }),
            ("decoration", |s| s.decoration = TextDecoration::Underline),
            ("case", |s| s.case = TextCase::Upper),
            ("variations", |s| {
                s.variations.insert("wght".to_owned(), 550.0);
            }),
        ];
        for (name, change) in changes {
            let mut changed = base.clone();
            change(&mut changed);
            assert_ne!(
                k,
                key(&changed, "Aa", 2.0, 0xffffff),
                "the key changes with the {name}"
            );
        }

        assert_ne!(k, key(&base, "Bb", 2.0, 0xffffff), "the text");
        assert_ne!(k, key(&base, "Aa", 1.0, 0xffffff), "the scale");
        assert_ne!(k, key(&base, "Aa", 2.0, 0x000000), "the ink");
    }

    // ─── the cache ───────────────────────────────────────────────────────

    /// A blank image of `width` x `height` device pixels.
    fn fake_image(width: u32, height: u32) -> Arc<RenderImage> {
        let buffer = RgbaImage::from_raw(width, height, vec![0u8; (width * height * 4) as usize])
            .expect("a buffer of the right length");
        Arc::new(RenderImage::new(vec![Frame::new(buffer)]))
    }

    #[test]
    fn a_cached_preview_costs_no_budget() {
        let cache = FontPreviewCache::default();
        let style = style();
        let k = key(&style, "Aa", 2.0, 0xffffff);
        cache.borrow_mut().insert(k, Some(fake_image(10, 10)));

        let mut budget = 0;
        assert!(
            texture(&cache, &style, "Aa", 2.0, 0xffffff, &mut budget).is_some(),
            "a hit is served with no budget"
        );
        assert_eq!(budget, 0);
    }

    #[test]
    fn a_miss_with_no_budget_renders_nothing() {
        let cache = FontPreviewCache::default();
        let mut budget = 0;
        assert!(texture(&cache, &style(), "Aa", 2.0, 0xffffff, &mut budget).is_none());
        assert!(cache.borrow().is_empty(), "a refused preview is not cached");
    }

    #[test]
    fn the_cache_starts_over_at_its_limit() {
        let cache = FontPreviewCache::default();
        for k in 0..MAX as u64 {
            store(&cache, k, None);
        }
        assert_eq!(cache.borrow().len(), MAX);
        store(&cache, MAX as u64, None);
        assert_eq!(cache.borrow().len(), 1, "a full cache starts over");
        assert!(cache.borrow().contains_key(&(MAX as u64)));
    }

    #[test]
    fn a_family_that_does_not_draw_itself_has_no_preview() {
        let cache = FontPreviewCache::default();
        let mut budget = 4;
        assert!(
            family(
                &cache,
                "Definitely Not A Font",
                12.0,
                2.0,
                0xffffff,
                &mut budget
            )
            .is_none(),
            "an unknown family has nothing to draw"
        );
        assert_eq!(budget, 4, "nothing was rendered");
    }

    // ─── the placement ───────────────────────────────────────────────────

    #[test]
    fn a_preview_that_fits_is_placed_whole() {
        let p = placement(
            size(px(200.0), px(50.0)),
            point(px(10.0), px(100.0)),
            400.0,
            60.0,
        );
        assert_eq!(
            p.image,
            Bounds::new(
                point(px(10.0), px(75.0)),
                size(px(200.0), px(50.0))
            )
        );
        assert_eq!(p.clip, p.image);
        assert_eq!(p.shown, size(px(200.0), px(50.0)));
    }

    #[test]
    fn a_preview_is_clipped_from_the_middle_vertically_and_the_start_horizontally() {
        let p = placement(
            size(px(200.0), px(50.0)),
            point(px(10.0), px(100.0)),
            100.0,
            20.0,
        );
        // The image stays whole and centred; only the clip shrinks.
        assert_eq!(
            p.image,
            Bounds::new(
                point(px(10.0), px(75.0)),
                size(px(200.0), px(50.0))
            )
        );
        assert_eq!(
            p.clip,
            Bounds::new(
                point(px(10.0), px(90.0)),
                size(px(100.0), px(20.0))
            )
        );
        assert_eq!(p.shown, size(px(100.0), px(20.0)));
    }

    #[test]
    fn a_preview_asked_for_no_room_shows_nothing() {
        for (max_w, max_h) in [(0.0, 60.0), (400.0, 0.0), (-10.0, -10.0)] {
            let p = placement(
                size(px(200.0), px(50.0)),
                point(px(10.0), px(100.0)),
                max_w,
                max_h,
            );
            assert_eq!(p.shown, size(px(0.0), px(0.0)), "{max_w} x {max_h}");
            assert_eq!(p.clip.size, p.shown);
        }
    }

    // ─── the painting ────────────────────────────────────────────────────

    #[gpui::test]
    fn painting_through_a_canvas_clips_at_the_windows_scale(cx: &mut TestAppContext) {
        struct Host {
            image: Arc<RenderImage>,
            shown: Rc<Cell<f32>>,
        }

        impl Render for Host {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let image = Arc::clone(&self.image);
                let shown = self.shown.clone();
                div().size_full().child(
                    canvas(
                        |bounds, _, _| bounds,
                        move |bounds, _, window, _| {
                            shown.set(f32::from(paint(
                                window,
                                &image,
                                bounds.origin,
                                150.0,
                                100.0,
                            )));
                        },
                    )
                    .size_full(),
                )
            }
        }

        let shown = Rc::new(Cell::new(0.0));
        let (root, window) = cx.add_window_view(|_, _| Host {
            image: fake_image(200, 100),
            shown: Rc::clone(&shown),
        });
        // 200 x 100 device pixels at a forced scale of 2 is 100 x 50 points,
        // which fits; read as pixels it would be clipped to 150.
        window.update(|window, _| window.set_scale_factor(2.0));
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(300.0), px(200.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        assert_eq!(shown.get(), 100.0);
    }
}
