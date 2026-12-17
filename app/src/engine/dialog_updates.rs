//! The Updates surface's states.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/updates_ui.rs`, the presentation
//! only: the reference's flow is `craft_update::updater::Updater`, and Spool has
//! decided against that crate for its own updating backend. The states below
//! are what the UI shows whatever drives it, and `Unavailable` is the only one
//! reachable until that backend exists.
//!
//! The dialog's window is the next slice; today the states are shown in the
//! Preferences window.

use gpui::{div, prelude::*, px, rgb, AnyElement, Context, FontWeight};

use crate::theme;

/// What the updates surface is showing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    /// No updating backend is built into this app yet: checking waits on it.
    Unavailable,
    /// A check is running.
    Checking,
    /// The newest release is the one running.
    Current { version: String },
    /// Another release exists.
    Available { version: String },
    /// Its download, done as a percentage from 0 to 100.
    Downloading { version: String, percent: u8 },
    /// Downloaded: it installs when the app restarts.
    Ready { version: String },
    /// The check or the download failed.
    Failed { message: String },
}

impl UpdateState {
    /// The line the surface shows for it.
    pub fn line(&self) -> String {
        match self {
            Self::Unavailable => "Check for updates waits on Spool's update backend".to_owned(),
            Self::Checking => "Checking for updates…".to_owned(),
            Self::Current { version } => format!("Spool {version} is the latest"),
            Self::Available { version } => format!("Spool {version} is available"),
            Self::Downloading { version, percent } => {
                format!("Downloading Spool {version}: {percent}%")
            }
            Self::Ready { version } => {
                format!("Spool {version} is ready: it installs on restart")
            }
            Self::Failed { message } => format!("Could not update: {message}"),
        }
    }

    /// Whether a check could be started now: only with a backend that is not
    /// already working.
    pub fn can_check(&self) -> bool {
        matches!(
            self,
            Self::Unavailable | Self::Current { .. } | Self::Available { .. } | Self::Failed { .. }
        )
    }
}

/// What the Updates window asks its surface to do.
pub trait UpdatesHost: Sized + 'static {
    /// Close it.
    fn close_updates(&mut self, cx: &mut Context<Self>);
}

/// The Updates window: the state's line, the version, and the way to close it.
///
/// The reference's dialog has the flow's buttons (check, download, restart);
/// they wait for Spool's backend, so the window shows the state and closes.
pub fn updates_dialog<T: UpdatesHost>(state: &UpdateState, cx: &mut Context<T>) -> AnyElement {
    let mut card = div()
        .id("updates-dialog")
        .debug_selector(|| "updates-dialog".to_owned())
        .absolute()
        .left(px(330.0))
        .top(px(140.0))
        .w(px(320.0))
        .flex()
        .flex_col()
        .gap_2()
        .p(px(12.0))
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
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(theme::tokens_now().text))
                    .child("Software updates"),
            )
            .child(
                div()
                    .id("updates-close")
                    .debug_selector(|| "updates-close".to_owned())
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .bg(rgb(theme::tokens_now().field))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .child("Close")
                    .on_click(cx.listener(|host, _, _, cx| host.close_updates(cx))),
            ),
    );
    card = card.child(
        div()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_secondary))
            .child(state.line()),
    );
    card = card.child(
        div()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .child(format!("Spool {}", env!("CARGO_PKG_VERSION"))),
    );
    card.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    use gpui::{
        point, prelude::*, size, Context, Entity, Modifiers, Render, TestAppContext, Window,
    };
    use std::cell::Cell;
    use std::rc::Rc;

    #[test]
    fn each_state_says_what_it_is() {
        assert_eq!(
            UpdateState::Unavailable.line(),
            "Check for updates waits on Spool's update backend"
        );
        assert_eq!(UpdateState::Checking.line(), "Checking for updates…");
        assert_eq!(
            UpdateState::Current {
                version: "1.2".to_owned()
            }
            .line(),
            "Spool 1.2 is the latest"
        );
        assert_eq!(
            UpdateState::Available {
                version: "2.0".to_owned()
            }
            .line(),
            "Spool 2.0 is available"
        );
        assert_eq!(
            UpdateState::Downloading {
                version: "2.0".to_owned(),
                percent: 40
            }
            .line(),
            "Downloading Spool 2.0: 40%"
        );
        assert_eq!(
            UpdateState::Ready {
                version: "2.0".to_owned()
            }
            .line(),
            "Spool 2.0 is ready: it installs on restart"
        );
        assert_eq!(
            UpdateState::Failed {
                message: "offline".to_owned()
            }
            .line(),
            "Could not update: offline"
        );
    }

    #[gpui::test]
    fn the_window_shows_the_state_and_closes(cx: &mut TestAppContext) {
        struct Host {
            closed: Rc<Cell<usize>>,
        }
        impl UpdatesHost for Host {
            fn close_updates(&mut self, _cx: &mut Context<Self>) {
                self.closed.set(self.closed.get() + 1);
            }
        }
        impl Render for Host {
            fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                updates_dialog(&UpdateState::Unavailable, cx)
            }
        }
        let closed = Rc::new(Cell::new(0));
        let (view, window) = cx.add_window_view(|_, _| Host {
            closed: Rc::clone(&closed),
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(800.0), px(600.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        let close = window
            .debug_bounds("updates-close")
            .expect("the window draws its close");
        window.simulate_click(close.center(), Modifiers::none());
        window.run_until_parked();
        assert_eq!(closed.get(), 1, "the host is asked to close it");
    }

    #[test]
    fn a_check_is_offered_unless_one_is_running_or_a_download_waits() {
        assert!(
            UpdateState::Unavailable.can_check(),
            "a backend may still check"
        );
        assert!(!UpdateState::Checking.can_check());
        assert!(!UpdateState::Downloading {
            version: "2.0".to_owned(),
            percent: 10
        }
        .can_check());
        assert!(!UpdateState::Ready {
            version: "2.0".to_owned()
        }
        .can_check());
        assert!(
            UpdateState::Failed {
                message: "offline".to_owned()
            }
            .can_check(),
            "a failed check can be retried"
        );
    }
}
