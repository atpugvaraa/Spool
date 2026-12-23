//! The UI palette: the reference's design tokens, in Spool's own colours, as flat `0xRRGGBB`.
//!
//! The reference (`vendor/figcraft/crates/ui-egui/src/theme.rs`) keeps its palette in a
//! [`Tokens`] struct of egui `Color32`s. Spool draws with `u32` colours, so the struct here keeps
//! the reference's fields as `u32`, and [`tokens`] picks one by
//! [`Appearance`].
//!
//! The named constants are views into the dark palette, so the call sites written before the
//! port keep their names.

#![expect(
    dead_code,
    reason = "the palette and its maths are ported before the UI reads them; the tests exercise what the app does not yet"
)]

/// One palette: the reference's tokens, each colour as `0xRRGGBB`.
///
/// `shadow` is the black the reference draws with an alpha; a flat `0xRRGGBB` colour carries no
/// alpha, so the transparency stays a paint-time concern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tokens {
    pub dark: bool,
    pub bg: u32,
    pub panel: u32,
    pub canvas: u32,
    pub border: u32,
    pub border_strong: u32,
    pub text: u32,
    pub text_secondary: u32,
    /// Dim text: disabled controls, placeholders, hints. At least 3:1 against the panels, fields
    /// and selected rows, yet dimmer than `text_secondary`.
    pub text_tertiary: u32,
    pub icon: u32,
    pub icon_secondary: u32,
    pub hover: u32,
    pub pressed: u32,
    pub field: u32,
    pub field_hover_border: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_on: u32,
    pub accent_text: u32,
    pub selected_row: u32,
    pub selected_row_child: u32,
    /// Component, variant and instance names and icons in the panels: at least 4.5:1 (WCAG AA
    /// for text) on the panel, on a hovered row and on `component_row`. The canvas keeps its own
    /// component colour for its outlines and labels.
    pub component: u32,
    /// A selected component's row in the Layers panel.
    pub component_row: u32,
    /// The rows inside a selected component: a tone of its row (`selected_row_child` is the plain
    /// selection's).
    pub component_row_child: u32,
    pub danger: u32,
    pub success: u32,
    pub warning: u32,
    pub guide: u32,
    /// Auto layout padding grips on the canvas.
    pub padding_grip: u32,
    /// Contrasting edge around padding grips, including their dimmed state.
    pub padding_grip_border: u32,
    pub tab_bar: u32,
    pub tab_active: u32,
    pub shadow: u32,
    pub menu: u32,
    pub menu_text: u32,
    pub menu_hover: u32,
    pub menu_dim: u32,
    /// The ring around the control with the keyboard (keyboard navigation): at least 3:1 against
    /// the panels and the canvas.
    pub focus: u32,
}

/// Which of the reference's two palettes to draw with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Appearance {
    Light,
    Dark,
}

/// The light palette: Spool's warm ink and paper, with GDG blue. The tests hold its contrast.
pub const LIGHT: Tokens = Tokens {
    dark: false,
    bg: 0xffffff,
    panel: 0xffffff,
    canvas: 0xf2efe8,
    border: 0xe6e1d6,
    border_strong: 0xd8d2c5,
    text: 0x1e1d1a,
    text_secondary: 0x65625b,
    text_tertiary: 0x7f7b72,
    icon: 0x1e1d1a,
    icon_secondary: 0x6f6b63,
    hover: 0xf4f1ea,
    pressed: 0xe9e4d9,
    field: 0xf4f1ea,
    field_hover_border: 0xe6e1d6,
    accent: 0x4285f4,
    accent_hover: 0x5c9bff,
    accent_on: 0x0b1a33,
    accent_text: 0x1a67d2,
    selected_row: 0xe3edfd,
    selected_row_child: 0xf1f6fe,
    component: 0x8638f0,
    component_row: 0xf1e9ff,
    component_row_child: 0xf8f4ff,
    danger: 0xd93025,
    success: 0x188038,
    warning: 0xfbbc04,
    guide: 0xf24822,
    padding_grip: 0xf2488c,
    padding_grip_border: 0xffffff,
    tab_bar: 0xebe7de,
    tab_active: 0xffffff,
    shadow: 0x000000,
    menu: 0x1b1c1a,
    menu_text: 0xffffff,
    menu_hover: 0x1a67d2,
    menu_dim: 0xa8a397,
    focus: 0x1a67d2,
};

/// The dark palette: cream on the GDG TIET near-black.
pub const DARK: Tokens = Tokens {
    dark: true,
    bg: 0x1b1c1a,
    panel: 0x1b1c1a,
    canvas: 0x111210,
    border: 0x343531,
    border_strong: 0x4a4b46,
    text: 0xf4efe5,
    text_secondary: 0xc9c4b8,
    text_tertiary: 0x8b877c,
    icon: 0xf4efe5,
    icon_secondary: 0xc9c4b8,
    hover: 0x2a2b28,
    pressed: 0x363733,
    field: 0x2a2b28,
    field_hover_border: 0x42433e,
    accent: 0x4285f4,
    accent_hover: 0x5c9bff,
    accent_on: 0x0b1a33,
    accent_text: 0x8ab6ff,
    selected_row: 0x1c3558,
    selected_row_child: 0x192a42,
    component: 0xd27cff,
    component_row: 0x33294a,
    component_row_child: 0x2b2440,
    danger: 0xea4335,
    success: 0x34a853,
    warning: 0xfbbc04,
    guide: 0xf24822,
    padding_grip: 0xf2488c,
    padding_grip_border: 0xffffff,
    tab_bar: 0x111210,
    tab_active: 0x1b1c1a,
    shadow: 0x000000,
    menu: 0x111210,
    menu_text: 0xffffff,
    menu_hover: 0x1a67d2,
    menu_dim: 0xa8a397,
    focus: 0x4285f4,
};

/// The palette for `appearance`.
/// The appearance the interface draws in, as runtime state.
static APPEARANCE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);

/// The appearance the interface draws in (dark until something sets it).
pub fn appearance() -> Appearance {
    if APPEARANCE.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        Appearance::Light
    } else {
        Appearance::Dark
    }
}

/// Draw in `appearance` from the next frame on: a surface that reads
/// [`tokens_now`] where it draws changes with it.
pub fn set_appearance(appearance: Appearance) {
    let code = match appearance {
        Appearance::Light => 0,
        Appearance::Dark => 1,
    };
    APPEARANCE.store(code, std::sync::atomic::Ordering::Relaxed);
}

/// The palette of the current appearance, read where an element is drawn.
pub fn tokens_now() -> Tokens {
    tokens(appearance())
}

pub fn tokens(appearance: Appearance) -> Tokens {
    match appearance {
        Appearance::Light => LIGHT,
        Appearance::Dark => DARK,
    }
}

// The dark palette under the names the rest of the UI already uses: each is a view into `DARK`.
pub const WINDOW: u32 = DARK.bg;
pub const CANVAS: u32 = DARK.canvas;
pub const SURFACE: u32 = DARK.panel;
pub const SURFACE_RAISED: u32 = DARK.field;
pub const SURFACE_HOVER: u32 = DARK.hover;
pub const BORDER: u32 = DARK.border;
pub const TEXT: u32 = DARK.text;
pub const TEXT_SECONDARY: u32 = DARK.text_secondary;
pub const TEXT_MUTED: u32 = DARK.text_tertiary;
pub const ACCENT: u32 = DARK.accent;
pub const ACCENT_WASH: u32 = DARK.selected_row;
/// A message that needs a decision or marks a conflict.
pub const DANGER: u32 = DARK.danger;

// Spool-only for now: the reference has no role for these, so they keep their Spool values until
// the audit names one.
/// Alignment guides. Figma's magenta, and for the same reason: no document content is this
/// colour, so a guide never reads as part of the artwork.
pub const SNAP_GUIDE: u32 = 0xff4d8d;

pub const PAPER: u32 = 0xe9e6de;
pub const INK: u32 = 0x222522;
pub const SAGE: u32 = 0x9da993;
pub const SAND: u32 = 0xd7cbb5;

/// The bright brand blue for solid surfaces (the reference's `BRAND`): the `accent` of both
/// palettes.
pub const BRAND: u32 = DARK.accent;
/// The contrast-safe blue for thin selection outlines and white-on-blue labels (the reference's
/// `ACCENT`; the Spool name [`ACCENT`] points at the bright blue instead). It reaches 4.5:1 on
/// white and 3:1 on the dark canvas.
pub const ACCENT_DEEP: u32 = DARK.menu_hover;

/// One `0..=1` channel of a `0xRRGGBB` colour, as the reference's `c` hands it to the maths.
fn channel(color: u32, shift: u32) -> f32 {
    ((color >> shift) & 0xff) as f32 / 255.0
}

/// The relative luminance (WCAG) of an opaque `0xRRGGBB` colour.
pub fn luminance(color: u32) -> f32 {
    let lin = |c: f32| {
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(channel(color, 16))
        + 0.7152 * lin(channel(color, 8))
        + 0.0722 * lin(channel(color, 0))
}

/// The WCAG contrast ratio between two opaque `0xRRGGBB` colours.
pub fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
    if a > b {
        a / b
    } else {
        b / a
    }
}

/// A fill under white text: the darker blue stands in for the bright one.
pub fn under_white(color: u32) -> u32 {
    if color == BRAND {
        ACCENT_DEEP
    } else {
        color
    }
}

/// The canvas overlays draw on a page of `page`: whichever of the brand blue and the
/// darker accent contrasts more with it (the reference's `canvas_accent` arithmetic, without the
/// egui context that remembers the page).
pub fn canvas_accent(page: u32) -> u32 {
    if contrast(BRAND, page) > contrast(ACCENT_DEEP, page) {
        BRAND
    } else {
        ACCENT_DEEP
    }
}

/// The appearance last copied into this app's prebuilt-component theme.
struct SyncedAppearance(u8);
impl gpui::Global for SyncedAppearance {}

/// Copy the current palette into gpui-component's theme, so a prebuilt control and Spool's own
/// drawing read one palette. Cheap when nothing changed; the shell calls it every frame, which
/// is how a light/dark switch (from anywhere that calls [`set_appearance`]) reaches the
/// components. Does nothing before `gpui_component::init` has run.
pub fn sync_components(cx: &mut gpui::App) {
    use gpui_component::theme::{Theme, ThemeMode};
    use std::sync::atomic::Ordering;

    let code = APPEARANCE.load(Ordering::Relaxed);
    let synced = cx.try_global::<SyncedAppearance>().map(|s| s.0);
    if synced == Some(code) || !cx.has_global::<Theme>() {
        return;
    }
    let t = tokens_now();
    let mode = if t.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    // Switching mode loads that mode's registered colours, so the palette goes on in a second
    // update (gpui-component's `Theme::update` docs say why).
    Theme::change(mode, None, cx);
    if cx.has_global::<ely_core::theme::Theme>() {
        let ely = if t.dark {
            ely_core::theme::Mode::Dark
        } else {
            ely_core::theme::Mode::Light
        };
        ely_core::theme::Theme::set_mode_now(ely, cx);
    }
    Theme::update(cx, |theme| {
        let c = |rgb: u32| gpui::Hsla::from(gpui::rgb(rgb));
        let colors = &mut theme.colors;
        colors.background = c(t.panel);
        colors.foreground = c(t.text);
        colors.border = c(t.border);
        colors.input = c(t.border);
        colors.ring = c(t.focus);
        colors.caret = c(t.text);
        colors.selection = c(t.selected_row);
        colors.muted = c(t.field);
        colors.muted_foreground = c(t.text_tertiary);
        colors.accent = c(t.hover);
        colors.accent_foreground = c(t.text);
        colors.primary = c(t.accent);
        colors.primary_hover = c(t.accent_hover);
        colors.primary_active = c(t.accent_hover);
        colors.primary_foreground = c(t.accent_on);
        colors.button_primary = c(t.accent);
        colors.button_primary_hover = c(t.accent_hover);
        colors.button_primary_active = c(t.accent_hover);
        colors.button_primary_foreground = c(t.accent_on);
        colors.secondary = c(t.field);
        colors.secondary_hover = c(t.hover);
        colors.secondary_active = c(t.pressed);
        colors.secondary_foreground = c(t.text);
        colors.danger = c(t.danger);
        colors.success = c(t.success);
        colors.warning = c(t.warning);
        colors.link = c(t.accent_text);
        colors.popover = c(t.menu);
        colors.popover_foreground = c(t.menu_text);
        colors.list_hover = c(t.hover);
        colors.list_active = c(t.selected_row);
        colors.sidebar = c(t.panel);
        colors.sidebar_foreground = c(t.text);
        colors.sidebar_border = c(t.border);
        colors.tab_bar = c(t.tab_bar);
        colors.tab_active = c(t.tab_active);
        colors.tab_foreground = c(t.text_secondary);
        colors.tab_active_foreground = c(t.text);
        colors.title_bar = c(t.tab_bar);
        colors.title_bar_border = c(t.border);
        colors.window_border = c(t.border);
        // Spool's controls: 11 px text on 5 px corners.
        theme.font_size = gpui::px(11.0);
        theme.radius = gpui::px(5.0);
    });
    cx.set_global(SyncedAppearance(code));
}

#[cfg(test)]
mod tests {
    #[gpui::test]
    fn the_components_follow_the_palette(cx: &mut gpui::TestAppContext) {
        use gpui_component::theme::Theme;
        cx.update(crate::lifecycle::install);
        let before = appearance();
        for appearance in [Appearance::Light, Appearance::Dark] {
            set_appearance(appearance);
            cx.update(sync_components);
            let t = tokens(appearance);
            let (dark, background, primary) = cx.update(|cx| {
                let theme = Theme::global(cx);
                (
                    theme.is_dark(),
                    theme.colors.background,
                    theme.colors.primary,
                )
            });
            assert_eq!(dark, t.dark);
            assert_eq!(background, gpui::Hsla::from(gpui::rgb(t.panel)));
            assert_eq!(primary, gpui::Hsla::from(gpui::rgb(t.accent)));
        }
        set_appearance(before);
    }

    #[test]
    fn the_appearance_is_runtime_state() {
        let before = appearance();
        set_appearance(Appearance::Light);
        assert_eq!(appearance(), Appearance::Light);
        assert_eq!(tokens_now(), LIGHT);
        set_appearance(Appearance::Dark);
        assert_eq!(tokens_now(), DARK, "the same function follows the setting");
        set_appearance(before);
    }

    use super::*;

    #[test]
    fn canvas_overlays_take_the_blue_that_stands_out_on_the_page() {
        assert_eq!(
            canvas_accent(DARK.canvas),
            BRAND,
            "the bright blue on a dark page"
        );
        assert_eq!(
            canvas_accent(0xffffff),
            ACCENT_DEEP,
            "the darker blue on a light page"
        );
        assert_eq!(canvas_accent(LIGHT.canvas), ACCENT_DEEP);
        // White text never sits on the bright blue.
        assert_eq!(under_white(BRAND), ACCENT_DEEP);
        assert_eq!(under_white(ACCENT_DEEP), ACCENT_DEEP);
        assert_eq!(under_white(DARK.component), DARK.component);
    }

    /// What the fields of [`Tokens`] promise, for whoever changes a colour next.
    #[test]
    fn both_palettes_can_be_read() {
        for t in [LIGHT, DARK] {
            let rows = [
                t.panel,
                t.hover,
                t.field,
                t.selected_row,
                t.selected_row_child,
            ];
            for row in rows {
                assert!(contrast(t.text, row) >= 7.0, "text on {row:06x}");
                assert!(
                    contrast(t.text_secondary, row) >= 4.5,
                    "labels on {row:06x}"
                );
                assert!(contrast(t.text_tertiary, row) >= 3.0, "hints on {row:06x}");
                assert!(contrast(t.accent_text, row) >= 4.5, "links on {row:06x}");
            }
            for row in [t.panel, t.hover, t.component_row] {
                assert!(contrast(t.component, row) >= 4.5, "components on {row:06x}");
            }
            assert!(contrast(t.accent_on, t.accent) >= 4.5);
            assert!(contrast(t.menu_text, t.menu_hover) >= 4.5);
            assert!(contrast(t.focus, t.panel) >= 3.0 && contrast(t.focus, t.canvas) >= 3.0);
        }
        assert!(
            contrast(ACCENT_DEEP, 0xffffff) >= 4.5 && contrast(ACCENT_DEEP, DARK.canvas) >= 3.0
        );
    }

    #[test]
    fn contrast_is_the_wcag_ratio() {
        assert!(
            (contrast(0x000000, 0xffffff) - 21.0).abs() < 0.001,
            "black on white is the maximum"
        );
        assert!(
            (contrast(0x777777, 0x777777) - 1.0).abs() < 0.001,
            "a colour against itself is the minimum"
        );
        assert_eq!(
            contrast(BRAND, DARK.canvas),
            contrast(DARK.canvas, BRAND),
            "the ratio is symmetric"
        );
        assert!(
            contrast(BRAND, DARK.canvas) > contrast(BRAND, 0xffffff),
            "the bright blue reads better on the dark page"
        );
    }

    #[test]
    fn the_appearances_are_the_reference_palettes() {
        assert!(!tokens(Appearance::Light).dark);
        assert!(tokens(Appearance::Dark).dark);
        assert_eq!(tokens(Appearance::Light), LIGHT);
        assert_eq!(tokens(Appearance::Dark), DARK);
        assert_ne!(LIGHT.canvas, DARK.canvas, "the two palettes differ");
        // The constants are views into the dark palette.
        assert_eq!(WINDOW, DARK.bg);
        assert_eq!(SURFACE, DARK.panel);
        assert_eq!(ACCENT, DARK.accent);
    }
}
