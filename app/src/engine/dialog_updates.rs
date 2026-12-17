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

#[cfg(test)]
mod tests {
    use super::*;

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
