//! Window-level state shared by the panels: the side panels' width limits and how they fit.
//!
//! Ported from figcraft's `ui-egui/src/state.rs`, only the part Spool does not already have
//! inline (its tabs live in the layers and inspector panels). The left and right tabs, the title
//! bar choice and the autosave encoding wait for the shell units that own them.

/// The left panel's widths: the least and most a drag of its edge gives. The limits are Figma's,
/// measured in the web app.
pub const LEFT_PANEL: std::ops::RangeInclusive<f32> = 240.0..=450.0;

/// The right panel's widths.
pub const RIGHT_PANEL: std::ops::RangeInclusive<f32> = 240.0..=500.0;

/// The width both panels open at.
pub const PANEL_DEFAULT: f32 = 240.0;

/// Windows narrower than this (logical points: phones, portrait tablets) show one side panel at
/// a time over the canvas, opened from two buttons, instead of both beside it.
pub const NARROW_WIDTH: f32 = 760.0;

/// What an open side panel leaves of a narrow window: the column of panel buttons.
pub const MOBILE_STRIP: f32 = 48.0;

/// The side panel a narrow window shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MobilePanel {
    Left,
    Right,
}

/// The least the canvas keeps beside the panels.
pub const CANVAS_MIN: f32 = 160.0;

/// The widths the side panels are drawn at in `avail` points (the window less the icon rail),
/// from the widths asked for (none while a panel is closed, which takes no room): each within
/// its limits, and narrower in a small window so the canvas keeps [`CANVAS_MIN`].
pub fn fit_panels(avail: f32, left: Option<f32>, right: Option<f32>) -> (f32, f32) {
    let fit = |w: f32, range: &std::ops::RangeInclusive<f32>, room: f32| {
        let w = if w.is_finite() { w } else { PANEL_DEFAULT };
        w.clamp(*range.start(), room.clamp(*range.start(), *range.end()))
    };
    let left_min = left.map_or(0.0, |_| *LEFT_PANEL.start());
    let right = right.map_or(0.0, |r| fit(r, &RIGHT_PANEL, avail - left_min - CANVAS_MIN));
    (
        left.map_or(0.0, |l| fit(l, &LEFT_PANEL, avail - right - CANVAS_MIN)),
        right,
    )
}

/// The widths a narrow window draws its panels at: one at a time, and the strip stays for the
/// buttons. `None` is a panel that is not shown.
pub fn narrow_widths(avail: f32, mobile: Option<MobilePanel>) -> (Option<f32>, Option<f32>) {
    let width = (avail - MOBILE_STRIP).max(0.0);
    match mobile {
        Some(MobilePanel::Left) => (Some(width), None),
        Some(MobilePanel::Right) => (None, Some(width)),
        None => (None, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_window_shows_one_panel_and_keeps_the_strip() {
        assert_eq!(
            narrow_widths(700.0, Some(MobilePanel::Left)),
            (Some(652.0), None)
        );
        assert_eq!(
            narrow_widths(700.0, Some(MobilePanel::Right)),
            (None, Some(652.0))
        );
        assert_eq!(narrow_widths(700.0, None), (None, None));
        assert_eq!(
            narrow_widths(40.0, Some(MobilePanel::Left)),
            (Some(0.0), None),
            "nothing left is nothing, not a negative width"
        );
    }

    #[test]
    fn a_wide_window_keeps_both_panels_as_asked() {
        assert_eq!(fit_panels(1200.0, Some(300.0), Some(400.0)), (300.0, 400.0));
    }

    #[test]
    fn a_small_window_leaves_the_canvas_its_least() {
        let (left, right) = fit_panels(900.0, Some(450.0), Some(500.0));
        assert_eq!(right, *RIGHT_PANEL.end(), "the right keeps its room first");
        assert_eq!(left, *LEFT_PANEL.start(), "the left gives way");
        assert_eq!(left + right + CANVAS_MIN, 900.0);
    }

    #[test]
    fn a_closed_panel_takes_no_room() {
        assert_eq!(fit_panels(1200.0, None, None), (0.0, 0.0));
        assert_eq!(fit_panels(1200.0, Some(300.0), None), (300.0, 0.0));
        assert_eq!(fit_panels(1200.0, None, Some(300.0)), (0.0, 300.0));
    }

    #[test]
    fn an_unusable_width_is_the_default() {
        assert_eq!(
            fit_panels(1200.0, Some(f32::NAN), Some(0.0)),
            (PANEL_DEFAULT, *RIGHT_PANEL.start())
        );
    }

    #[test]
    fn a_width_is_clamped_to_its_limits() {
        assert_eq!(
            fit_panels(1200.0, Some(10.0), Some(9999.0)),
            (*LEFT_PANEL.start(), *RIGHT_PANEL.end())
        );
    }
}
