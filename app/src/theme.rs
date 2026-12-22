//! The UI palette: the reference's design tokens as flat `0xRRGGBB` colours.
//!
//! The reference (`vendor/figcraft/crates/ui-egui/src/theme.rs`) keeps its palette in a
//! [`Tokens`] struct of egui `Color32`s. Spool draws with `u32` colours, so the struct here keeps
//! the reference's fields, with its light and dark values as `u32`, and [`tokens`] picks one by
//! [`Appearance`].
//!
//! The named constants are views into the dark palette, so the call sites written before the
//! port keep their names. A constant the reference has no role for keeps its Spool value until
//! the audit names one; the port is byte-for-byte only when every row has.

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

/// The reference's light palette (`Tokens::light`).
pub const LIGHT: Tokens = Tokens {
    dark: false,
    bg: 0xffffff,
    panel: 0xffffff,
    canvas: 0xf5f5f5,
    border: 0xe6e6e6,
    border_strong: 0xd9d9d9,
    text: 0x1e1e1e,
    // 4.7:1 on fields and hovered rows (#F5F5F5), 4.6:1 on selected rows: WCAG AA.
    text_secondary: 0x6e6e6e,
    // Dim text: 3.2:1 on the selected component row (#F1E9FF, the tightest of the rows it lands
    // on; #8A8A8A was 2.93:1 there), still dimmer than secondary text.
    text_tertiary: 0x848484,
    icon: 0x1e1e1e,
    icon_secondary: 0x757575,
    hover: 0xf5f5f5,
    pressed: 0xe6e6e6,
    field: 0xf5f5f5,
    field_hover_border: 0xe6e6e6,
    accent: 0x02da96,
    accent_hover: 0x00ad78,
    accent_on: 0x07352a,
    // Darker green keeps links and labels legible on white and selected rows.
    accent_text: 0x007a56,
    selected_row: 0xe0fbf1,
    selected_row_child: 0xf1fcf7,
    // A shade darker than the canvas purple: 5.5:1 on white, 4.7:1 on the selected component row
    // and 5.0:1 on a hovered row (the canvas purple reaches 3.8:1 and 4.1:1).
    component: 0x8638f0,
    component_row: 0xf1e9ff,
    component_row_child: 0xf8f4ff,
    danger: 0xf24822,
    success: 0x087d4f,
    warning: 0xffcd29,
    guide: 0xf24822,
    padding_grip: 0xf2488c,
    padding_grip_border: 0xffffff,
    tab_bar: 0xe8e8e8,
    tab_active: 0xffffff,
    shadow: 0x000000,
    menu: 0x1e1e1e,
    menu_text: 0xffffff,
    menu_hover: 0x00875f,
    menu_dim: 0x9a9a9a,
    focus: 0x007a56,
};

/// The reference's dark palette (`Tokens::dark`).
pub const DARK: Tokens = Tokens {
    dark: true,
    bg: 0x2c2c2c,
    panel: 0x2c2c2c,
    canvas: 0x1e1e1e,
    border: 0x444444,
    border_strong: 0x555555,
    text: 0xffffff,
    // Labels and secondary icons: 7:1 or more (WCAG AAA) on panels, fields, hovered and selected
    // rows (#B3B3B3 was 5.4:1 on a selected row), still greyer than text.
    text_secondary: 0xd0d0d0,
    text_tertiary: 0x888888,
    // White, as the text beside them.
    icon: 0xffffff,
    icon_secondary: 0xd0d0d0,
    hover: 0x383838,
    pressed: 0x444444,
    field: 0x383838,
    field_hover_border: 0x4d4d4d,
    accent: 0x02da96,
    accent_hover: 0x52e9b7,
    accent_on: 0x07352a,
    accent_text: 0x52e9b7,
    selected_row: 0x164236,
    selected_row_child: 0x12372d,
    // 5.4:1 on the panel, 4.6:1 on the selected component row, 4.5:1 on a hovered row.
    component: 0xd27cff,
    component_row: 0x3e3052,
    component_row_child: 0x362b47,
    danger: 0xf24822,
    success: 0x087d4f,
    warning: 0xffcd29,
    guide: 0xf24822,
    padding_grip: 0xf2488c,
    padding_grip_border: 0xffffff,
    tab_bar: 0x1e1e1e,
    tab_active: 0x2c2c2c,
    shadow: 0x000000,
    menu: 0x1e1e1e,
    menu_text: 0xffffff,
    menu_hover: 0x00875f,
    menu_dim: 0x9a9a9a,
    focus: 0x02da96,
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
pub const BORDER_SOFT: u32 = 0x22262b;
/// Alignment guides. Figma's magenta, and for the same reason: no document content is this
/// colour, so a guide never reads as part of the artwork.
pub const SNAP_GUIDE: u32 = 0xff4d8d;

pub const PAPER: u32 = 0xe9e6de;
pub const INK: u32 = 0x222522;
pub const SAGE: u32 = 0x9da993;
pub const SAND: u32 = 0xd7cbb5;

/// The bright brand green for solid surfaces (the reference's `BRAND`): the `accent` of both
/// palettes.
pub const BRAND: u32 = DARK.accent;
/// The contrast-safe green for thin selection outlines and white-on-green labels (the reference's
/// `ACCENT`; the Spool name [`ACCENT`] points at the bright green instead). It reaches 4.5:1 on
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

/// A fill under white text: the darker green stands in for the bright one.
pub fn under_white(color: u32) -> u32 {
    if color == BRAND {
        ACCENT_DEEP
    } else {
        color
    }
}

/// The green canvas overlays draw on a page of `page`: whichever of the brand green and the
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
    fn canvas_overlays_take_the_green_that_stands_out_on_the_page() {
        assert_eq!(
            canvas_accent(DARK.canvas),
            BRAND,
            "the bright green on a dark page"
        );
        assert_eq!(
            canvas_accent(0xffffff),
            ACCENT_DEEP,
            "the darker green on a light page"
        );
        assert_eq!(canvas_accent(LIGHT.canvas), ACCENT_DEEP);
        // White text never sits on the bright green.
        assert_eq!(under_white(BRAND), ACCENT_DEEP);
        assert_eq!(under_white(ACCENT_DEEP), ACCENT_DEEP);
        assert_eq!(under_white(DARK.component), DARK.component);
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
            "the bright green reads better on the dark page"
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
