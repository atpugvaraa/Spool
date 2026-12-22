//! The app's clocks: the frame clock background work reads, the toast's little state machine and
//! the seconds the UI's timers wait for.
//!
//! Ported from figcraft's `ui-egui/src/clock.rs`. The reference schedules egui repaints from
//! here; GPUI owns its own scheduling, so [`repaint_after`] returns the wait and the caller
//! schedules it.

/// How often open documents get an autosave checkpoint (seconds).
pub const AUTOSAVE_SECS: f64 = 30.0 * 60.0;

/// Most changed layers whose names are checked for CJK scripts one by one (beyond: all of them).
pub const CJK_CHANGES: usize = 10_000;

/// With auto-save on: how long after a file last changed it is saved, and how long a failed save
/// waits before trying again (seconds).
pub const AUTO_SAVE_SECS: f64 = 3.0;

/// How long a failed autosave waits before trying again (seconds).
pub const AUTO_SAVE_RETRY_SECS: f64 = 60.0;

/// How long a toast shows (seconds).
pub const TOAST_SECS: f64 = 3.0;

/// How long a toast has been showing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ToastClock {
    /// Raised, not drawn yet.
    Raised,
    /// Drawn once; the next frame starts the clock.
    Drawn,
    /// Showing since this time (UI clock, seconds).
    Since(f64),
}

impl ToastClock {
    /// Whether the toast still shows at `now` (UI clock, seconds), moving the clock along.
    ///
    /// Raised is the frame it was set in (it shows, and is Drawn next); Drawn is the first
    /// frame it is on screen (the count starts now); Since is when it started, and it is gone
    /// [`TOAST_SECS`] later.
    pub fn shows(&mut self, now: f64) -> bool {
        match *self {
            Self::Raised => {
                *self = Self::Drawn;
                true
            }
            Self::Drawn => {
                *self = Self::Since(now);
                true
            }
            Self::Since(since) => now - since < TOAST_SECS,
        }
    }
}

/// How long to wait before drawing another frame, when that is a real time.
///
/// The reference calls egui's `request_repaint_after`; with no context here, the wait is the
/// answer and the surface schedules it.
pub fn repaint_after(secs: f64) -> Option<std::time::Duration> {
    secs.is_finite()
        .then(|| std::time::Duration::from_secs_f64(secs.max(0.0)))
}

/// A monotonic clock for background work (autosave, recovery, capture deadlines).
///
/// The UI pass's time is stale off the UI thread, and wall-clock time can jump; an
/// [`Instant`](std::time::Instant) only moves forward. Tests drive deadlines directly with
/// [`FrameClock::set_test_now`].
pub struct FrameClock {
    origin: std::time::Instant,
    test_now: Option<f64>,
}

impl Default for FrameClock {
    /// Start the frame clock now, with no injected test time.
    fn default() -> Self {
        Self {
            origin: std::time::Instant::now(),
            test_now: None,
        }
    }
}

impl FrameClock {
    /// Seconds since the app started (or the injected test time).
    pub fn now(&self) -> f64 {
        self.test_now
            .unwrap_or_else(|| self.origin.elapsed().as_secs_f64())
    }

    /// Set a fake monotonic time (tests); `None` returns to the real clock.
    pub fn set_test_now(&mut self, secs: Option<f64>) {
        self.test_now = secs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_clock_runs_forward_and_a_test_time_replaces_it() {
        let mut clock = FrameClock::default();
        let first = clock.now();
        assert!(first >= 0.0 && first.is_finite());
        assert!(clock.now() >= first, "monotonic");
        clock.set_test_now(Some(1_000.0));
        assert_eq!(clock.now(), 1_000.0);
        clock.set_test_now(None);
        assert!(clock.now() < 1_000.0, "back to the real clock");
    }

    #[test]
    fn a_repaint_wait_is_a_real_time_or_nothing() {
        assert_eq!(
            repaint_after(0.25),
            Some(std::time::Duration::from_millis(250))
        );
        assert_eq!(repaint_after(-1.0), Some(std::time::Duration::ZERO));
        assert_eq!(repaint_after(f64::NAN), None);
        assert_eq!(repaint_after(f64::INFINITY), None);
    }

    #[test]
    fn a_toast_moves_from_raised_to_drawn_to_since() {
        assert_ne!(ToastClock::Raised, ToastClock::Drawn);
        assert_eq!(ToastClock::Since(1.5), ToastClock::Since(1.5));
        assert_ne!(ToastClock::Since(1.5), ToastClock::Since(2.0));
    }

    #[test]
    fn a_toast_shows_for_its_seconds() {
        let mut clock = ToastClock::Raised;
        assert!(clock.shows(1.0), "the frame it is raised in");
        assert_eq!(clock, ToastClock::Drawn);
        assert!(
            clock.shows(2.0),
            "the first frame on screen starts the count"
        );
        assert_eq!(clock, ToastClock::Since(2.0));
        assert!(clock.shows(2.0 + TOAST_SECS - 0.1), "still within its time");
        assert!(!clock.shows(2.0 + TOAST_SECS), "and gone at the end");
    }
}
