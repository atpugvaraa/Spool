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
    // Close only when the engine took it: closing on a failure would look like
    // the profile changed when nothing did.
    let applied = session
        .borrow_mut()
        .execute("file.colorProfile", &params(chosen, how))
        .is_ok();
    if applied {
        host.close_color_profile(cx);
    }
}

/// One line of the dialog's words.
fn hint(id: &'static str, text: String) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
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
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_secondary
        }))
        .cursor_pointer()
        .child(
            div()
                .text_color(rgb(if on {
                    theme::tokens_now().accent
                } else {
                    theme::tokens_now().text_tertiary
                }))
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
        .text_color(rgb(theme::tokens_now().text))
        .bg(rgb(match tone {
            Tone::Primary => theme::tokens_now().selected_row,
            Tone::Quiet => theme::tokens_now().field,
        }))
        .cursor_pointer()
        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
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
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border));
    card = card.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::tokens_now().text))
                    .child("Color profile"),
            )
            .child(
                div()
                    .id("color-profile-close")
                    .debug_selector(|| "color-profile-close".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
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

#[cfg(test)]
mod tests {
    use super::*;

    use figcraft_doc::NodeId;
    use gpui::{point, size, Entity, Modifiers, Render, TestAppContext, VisualTestContext};

    // ── The words ────────────────────────────────────────────────────────────

    #[test]
    fn the_current_profile_is_labelled_current() {
        assert_eq!(
            profile_label(ColorProfile::Srgb, ColorProfile::Srgb),
            "sRGB (current)"
        );
        assert_eq!(
            profile_label(ColorProfile::DisplayP3, ColorProfile::Srgb),
            "Display P3"
        );
        assert_eq!(
            profile_label(ColorProfile::DisplayP3, ColorProfile::DisplayP3),
            "Display P3 (current)"
        );
    }

    #[test]
    fn the_explanation_names_the_profile_being_chosen() {
        let text = change_explanation(ColorProfile::DisplayP3);
        assert!(text.starts_with(
            "Keep appearance converts every color value to Display P3 so colors look the same."
        ));
        assert!(text.contains("Keep values leaves the numbers as they are, so colors shift."));
        assert!(Apply::KeepAppearance.convert(), "keeping the look converts");
        assert!(!Apply::KeepValues.convert(), "keeping the values does not");
    }

    // ── The command ─────────────────────────────────────────────────────────

    /// A red rectangle, so converting its fill has something to change.
    fn red_rect(session: &mut Session) -> NodeId {
        let id = NodeId(
            session
                .execute(
                    "shape.rectangle",
                    &json!({ "x": 0, "y": 0, "width": 20, "height": 10 }),
                )
                .expect("a rectangle")["id"]
                .as_u64()
                .expect("an id"),
        );
        session
            .execute("fill.set", &json!({ "ids": [id], "color": "#FF0000" }))
            .expect("a fill");
        id
    }

    /// The layer's solid fill.
    fn fill(session: &Session, id: NodeId) -> figcraft_doc::color::Color {
        session
            .doc()
            .expect("the document")
            .node(id)
            .expect("the layer")
            .fills[0]
            .solid_color()
            .expect("a solid fill")
    }

    #[test]
    fn the_params_are_the_engines_own() {
        assert_eq!(
            params(ColorProfile::DisplayP3, Apply::KeepAppearance),
            json!({ "profile": "displayP3", "convert": true })
        );
        assert_eq!(
            params(ColorProfile::Srgb, Apply::KeepValues),
            json!({ "profile": "srgb", "convert": false })
        );
    }

    #[test]
    fn keeping_the_appearance_converts_the_values_and_keeping_them_does_not() {
        let mut session = Session::new();
        let id = red_rect(&mut session);
        let answer = session
            .execute(
                "file.colorProfile",
                &params(ColorProfile::DisplayP3, Apply::KeepAppearance),
            )
            .expect("a profile");
        assert_eq!(answer["changed"], json!(true));
        assert_eq!(
            session.doc().expect("the document").color_profile,
            ColorProfile::DisplayP3
        );
        assert_ne!(
            fill(&session, id).to_hex(),
            "FF0000",
            "the values were converted"
        );

        session.execute("edit.undo", &json!({})).expect("an undo");
        assert_eq!(
            session.doc().expect("the document").color_profile,
            ColorProfile::Srgb,
            "one undo step restores the profile and the values"
        );
        session
            .execute(
                "file.colorProfile",
                &params(ColorProfile::DisplayP3, Apply::KeepValues),
            )
            .expect("a profile");
        assert_eq!(
            fill(&session, id).to_hex(),
            "FF0000",
            "keeping the values leaves them alone"
        );
    }

    // ── The dialog, in a real window ────────────────────────────────────────

    /// A surface for the dialog to live on: it draws it and remembers what it
    /// was asked to do.
    struct Host {
        state: ColorProfileHandle,
        session: Rc<RefCell<Session>>,
        closed: Rc<RefCell<bool>>,
    }

    impl ColorProfileHost for Host {
        fn close_color_profile(&mut self, cx: &mut Context<Self>) {
            *self.closed.borrow_mut() = true;
            cx.notify();
        }
    }

    impl Render for Host {
        fn render(
            &mut self,
            _window: &mut gpui::Window,
            cx: &mut Context<Self>,
        ) -> impl IntoElement {
            color_profile_dialog(&self.state, &self.session, cx)
        }
    }

    /// Open a window with the dialog in it, on `current`.
    fn open(
        cx: &mut TestAppContext,
        session: Session,
        current: ColorProfile,
    ) -> (Entity<Host>, &mut VisualTestContext) {
        let state = Rc::new(RefCell::new(ColorProfileState::new(current)));
        let session = Rc::new(RefCell::new(session));
        let closed = Rc::new(RefCell::new(false));
        crate::engine::ui::test_window(cx, |_, _| Host {
            state,
            session,
            closed,
        })
    }

    /// Draw the dialog in the window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(700.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// The bounds of an element the dialog draws.
    fn bounds(
        window: &mut VisualTestContext,
        selector: &'static str,
    ) -> gpui::Bounds<gpui::Pixels> {
        window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the dialog draws {selector}"))
    }

    /// Click an element the dialog draws, then draw again.
    fn click(root: &Entity<Host>, window: &mut VisualTestContext, selector: &'static str) {
        let centre = bounds(window, selector).center();
        window.simulate_click(centre, Modifiers::none());
        window.run_until_parked();
        draw(root, window);
    }

    #[gpui::test]
    fn the_dialog_offers_both_profiles_and_the_two_ways_only_after_a_change(
        cx: &mut TestAppContext,
    ) {
        let (root, window) = open(cx, Session::new(), ColorProfile::Srgb);
        draw(&root, window);

        bounds(window, "color-profile-dialog");
        bounds(window, "color-profile-radio-srgb");
        bounds(window, "color-profile-radio-displayP3");
        bounds(window, "color-profile-choose-another");
        assert!(
            window
                .debug_bounds("color-profile-keep-appearance")
                .is_none(),
            "the current profile has nothing to apply"
        );
        assert!(window.debug_bounds("color-profile-keep-values").is_none());

        click(&root, window, "color-profile-radio-displayP3");
        bounds(window, "color-profile-change-hint");
        bounds(window, "color-profile-p3-note");
        bounds(window, "color-profile-keep-appearance");
        bounds(window, "color-profile-keep-values");
        assert!(window
            .debug_bounds("color-profile-choose-another")
            .is_none());

        click(&root, window, "color-profile-radio-srgb");
        assert!(
            window
                .debug_bounds("color-profile-keep-appearance")
                .is_none(),
            "picking the current profile again takes the two ways away"
        );
    }

    #[gpui::test]
    fn keep_appearance_applies_the_profile_and_closes(cx: &mut TestAppContext) {
        let (root, window) = open(cx, Session::new(), ColorProfile::Srgb);
        draw(&root, window);

        click(&root, window, "color-profile-radio-displayP3");
        click(&root, window, "color-profile-keep-appearance");

        let profile = root.read_with(cx, |host, _| {
            host.session
                .borrow()
                .doc()
                .expect("the document")
                .color_profile
        });
        assert_eq!(profile, ColorProfile::DisplayP3);
        assert!(root.read_with(cx, |host, _| *host.closed.borrow()));
    }

    #[gpui::test]
    fn keep_values_leaves_the_colors_alone(cx: &mut TestAppContext) {
        let mut session = Session::new();
        let id = red_rect(&mut session);
        let (root, window) = open(cx, session, ColorProfile::Srgb);
        draw(&root, window);

        click(&root, window, "color-profile-radio-displayP3");
        click(&root, window, "color-profile-keep-values");

        assert_eq!(
            root.read_with(cx, |host, _| fill(&host.session.borrow(), id))
                .to_hex(),
            "FF0000",
            "the numbers stayed, only the space they mean changed"
        );
        assert_eq!(
            root.read_with(cx, |host, _| host
                .session
                .borrow()
                .doc()
                .expect("the document")
                .color_profile),
            ColorProfile::DisplayP3
        );
    }

    #[gpui::test]
    fn the_close_button_asks_the_host_to_close(cx: &mut TestAppContext) {
        let (root, window) = open(cx, Session::new(), ColorProfile::Srgb);
        draw(&root, window);

        click(&root, window, "color-profile-close");
        assert!(root.read_with(cx, |host, _| *host.closed.borrow()));
    }
}
