//! The colour profile dialog: pick sRGB or Display P3 for the file.
//!
//! # What this module owns
//!
//! The pending choice and the dialog that shows it. [`ColorProfileState`] is the
//! profile picked but not applied; [`params`] is the `file.colorProfile` call a
//! choice describes; [`color_profile_dialog`] draws the two profiles, the
//! explanation of what applying one does, and the two ways to apply it (keep the
//! colours' appearance, or keep their values).
//!
//! # The reference
//!
//! figcraft's `crates/ui-egui/src/dialogs/color_profile.rs` is the
//! specification. The engine's own `file.colorProfile` command does the work:
//! the dialog never touches colour values itself, it sends the profile and
//! whether to convert.
//!
//! # Where this differs from figcraft, and why
//!
//! - **The dialog is a card over the canvas, not its own window.** It follows
//!   `dialog_find.rs`, the other dialog ported this way.
//! - **The radio is a row with a dot.** GPUI has no radio widget here, so the
//!   dot and its label are a clickable row, as `dialog_find.rs` draws its boxes.
//! - **The open state is the registry's.** The dialog's handle holds only the
//!   pending profile; closing is asked of the host, which owns the registry.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::color::ColorProfile;
use figcraft_engine::Session;
use gpui::prelude::*;
use gpui::{div, px, rgb, AnyElement, Context, Div, Stateful};
use serde_json::{json, Value};

use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The words and the choice
// ═══════════════════════════════════════════════════════════════════════════

/// A profile's radio label, in figcraft's words: the current one says so.
pub fn profile_label(profile: ColorProfile, current: ColorProfile) -> String {
    if profile == current {
        format!("{} (current)", profile.label())
    } else {
        profile.label().to_owned()
    }
}

/// What changing to `chosen` does, in figcraft's words.
pub fn change_explanation(chosen: ColorProfile) -> String {
    format!(
        "Keep appearance converts every color value to {} so colors look the same. \
         Keep values leaves the numbers as they are, so colors shift.",
        chosen.label()
    )
}

/// The way a profile change treats the file's colour values.
///
/// An enum rather than a `bool`: a call site that reads `true` says nothing
/// about what is true, and the command's `convert` parameter has exactly two
/// meanings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Apply {
    /// Convert every value, so colours look the same.
    KeepAppearance,
    /// Leave the values, so colours shift.
    KeepValues,
}

impl Apply {
    /// The `file.colorProfile` `convert` parameter.
    pub fn convert(self) -> bool {
        match self {
            Apply::KeepAppearance => true,
            Apply::KeepValues => false,
        }
    }
}

/// The `file.colorProfile` parameters a choice describes.
pub fn params(chosen: ColorProfile, how: Apply) -> Value {
    json!({ "profile": chosen.id(), "convert": how.convert() })
}

// ═══════════════════════════════════════════════════════════════════════════
// The dialog
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface hosting the colour profile dialog must be able to do.
///
/// The dialog draws and sends the command; the surface owns the registry that
/// says whether it is open.
pub trait ColorProfileHost: Sized + 'static {
    /// Close the dialog.
    fn close_color_profile(&mut self, cx: &mut Context<Self>);
}

/// The dialog's own state: the profile picked, not yet applied.
///
/// Presentation only: never in the document. It opens on the file's current
/// profile, as figcraft's `ui.color_profile` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorProfileState {
    /// The profile the dialog shows as picked.
    pub chosen: ColorProfile,
}

impl ColorProfileState {
    /// The state a dialog starts in, over the file's current profile.
    pub fn new(current: ColorProfile) -> Self {
        Self { chosen: current }
    }
}

/// The shared state a surface holds for the dialog.
pub type ColorProfileHandle = Rc<RefCell<ColorProfileState>>;

/// How loud a button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    /// The dialog's main action.
    Primary,
    /// A secondary action.
    Quiet,
}

/// Apply the choice to the file, then close the dialog.
fn apply<T: ColorProfileHost>(
    host: &mut T,
    state: &ColorProfileHandle,
    session: &Rc<RefCell<Session>>,
    how: Apply,
    cx: &mut Context<T>,
) {
    let chosen = state.borrow().chosen;
    let _ = session
        .borrow_mut()
        .execute("file.colorProfile", &params(chosen, how));
    host.close_color_profile(cx);
}

/// One line of the dialog's words.
fn hint(id: &'static str, text: String) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .text_xs()
        .text_color(rgb(theme::TEXT_SECONDARY))
        .child(text)
}

/// One radio row: the dot and its label.
fn radio<T: ColorProfileHost>(
    id: &'static str,
    on: bool,
    label: String,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex()
        .items_center()
        .gap_1()
        .h(px(20.0))
        .text_xs()
        .text_color(rgb(if on {
            theme::TEXT
        } else {
            theme::TEXT_SECONDARY
        }))
        .cursor_pointer()
        .child(
            div()
                .text_color(rgb(if on { theme::ACCENT } else { theme::TEXT_MUTED }))
                .child(if on { "◉" } else { "○" }),
        )
        .child(label)
        .on_click(cx.listener(move |host, _, _, cx| on_click(host, cx)))
}

/// One small text button.
fn button<T: ColorProfileHost>(
    id: &'static str,
    label: &'static str,
    tone: Tone,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .h(px(22.0))
        .px(px(8.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_xs()
        .text_color(rgb(theme::TEXT))
        .bg(rgb(match tone {
            Tone::Primary => theme::ACCENT_WASH,
            Tone::Quiet => theme::SURFACE_RAISED,
        }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::SURFACE_HOVER)))
        .child(label)
        .on_click(cx.listener(move |host, _, _, cx| on_click(host, cx)))
}

/// The colour profile of the file: its current profile, the two profiles to
/// pick from, and (once another is picked) the two ways to apply it, through
/// the engine's `file.colorProfile`.
pub fn color_profile_dialog<T: ColorProfileHost>(
    state: &ColorProfileHandle,
    session: &Rc<RefCell<Session>>,
    cx: &mut Context<T>,
) -> AnyElement {
    let current = {
        let session = session.borrow();
        session.doc().ok().map(|doc| doc.color_profile)
    };
    // figcraft closes the dialog when the file has no profile to show; the
    // registry owns the open state here, so this only draws nothing.
    let Some(current) = current else {
        return div().into_any_element();
    };
    let chosen = state.borrow().chosen;

    let mut card = div()
        .id("color-profile-dialog")
        .debug_selector(|| "color-profile-dialog".to_owned())
        .absolute()
        .left(px(260.0))
        .top(px(120.0))
        .w(px(340.0))
        .flex()
        .flex_col()
        .gap_2()
        .p(px(10.0))
        .rounded_md()
        .bg(rgb(theme::WINDOW))
        .border_1()
        .border_color(rgb(theme::BORDER));
    card = card.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::TEXT))
                    .child("Color profile"),
            )
            .child(
                div()
                    .id("color-profile-close")
                    .debug_selector(|| "color-profile-close".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::TEXT_MUTED))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(theme::TEXT)))
                    .child("×")
                    .on_click(cx.listener(|host, _, _, cx| host.close_color_profile(cx))),
            ),
    );
    card = card.child(hint(
        "color-profile-space-hint",
        "Color values in this file are in this color space.".to_owned(),
    ));
    for profile in ColorProfile::ALL {
        let label = profile_label(profile, current);
        let picked = {
            let state = Rc::clone(state);
            move |_: &mut T, cx: &mut Context<T>| {
                state.borrow_mut().chosen = profile;
                cx.notify();
            }
        };
        card = card.child(radio(
            match profile {
                ColorProfile::Srgb => "color-profile-radio-srgb",
                ColorProfile::DisplayP3 => "color-profile-radio-displayP3",
            },
            chosen == profile,
            label,
            picked,
            cx,
        ));
    }
    if chosen == current {
        return card
            .child(hint(
                "color-profile-choose-another",
                "Choose another profile to change it.".to_owned(),
            ))
            .into_any_element();
    }
    card = card.child(hint(
        "color-profile-change-hint",
        change_explanation(chosen),
    ));
    if !chosen.is_srgb() {
        card = card.child(hint(
            "color-profile-p3-note",
            "The canvas previews colors in sRGB; PNG, JPG and WebP exports that use \
             the file's profile are tagged Display P3."
                .to_owned(),
        ));
    }
    let keep_appearance = {
        let state = Rc::clone(state);
        let session = Rc::clone(session);
        move |host: &mut T, cx: &mut Context<T>| {
            apply(host, &state, &session, Apply::KeepAppearance, cx);
        }
    };
    let keep_values = {
        let state = Rc::clone(state);
        let session = Rc::clone(session);
        move |host: &mut T, cx: &mut Context<T>| {
            apply(host, &state, &session, Apply::KeepValues, cx);
        }
    };
    card.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .mt(px(2.0))
            .child(button(
                "color-profile-keep-appearance",
                "Keep appearance",
                Tone::Primary,
                keep_appearance,
                cx,
            ))
            .child(button(
                "color-profile-keep-values",
                "Keep values",
                Tone::Quiet,
                keep_values,
                cx,
            )),
    )
    .into_any_element()
}
