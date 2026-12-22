//! Field wheel: Preferences ▸ Scroll over a focused number field to change it
//! (`pref.wheelStepsFields`, off by default): the scroll wheel over the number field that has
//! the keyboard steps it as the arrow keys do (up adds, Shift the big step).
//!
//! A field without the keyboard never takes the wheel, so the panels scroll as before; the
//! caller decides that by passing [`WheelSteps::Off`]. A trackpad scroll is carried in points
//! until it makes a whole notch, so slow scrolling still steps instead of being lost.
//!
//! Ported from figcraft `ui-egui`'s `widgets/field_wheel.rs`.

/// Points of trackpad scrolling that make one step (a field's height).
pub const POINTS_PER_STEP: f32 = 24.0;

/// What one scroll event counts its delta in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WheelUnit {
    /// A mouse wheel: the delta's sign is one notch, whatever its size.
    Notch,
    /// A trackpad: the delta is points, and [`POINTS_PER_STEP`] of them make one notch.
    Point,
}

/// How big a step one notch asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    /// The arrow keys' step.
    Small,
    /// Shift: the bigger step.
    Big,
}

/// One scroll event over a field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wheel {
    /// How far the wheel turned: notches, or points on a trackpad.
    pub delta: f32,
    /// What [`delta`](Self::delta) counts.
    pub unit: WheelUnit,
    /// Whether Shift asks for the big step.
    pub precision: Precision,
}

impl Wheel {
    /// The scroll of `(x, y)`: the vertical delta, or the horizontal one when the wheel is
    /// sideways (Shift turns a wheel sideways on some systems).
    pub fn new(x: f32, y: f32, unit: WheelUnit, precision: Precision) -> Self {
        Self {
            delta: if y != 0.0 { y } else { x },
            unit,
            precision,
        }
    }
}

/// Whether Preferences ask the wheel to step fields (off by default).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WheelSteps {
    /// The wheel only scrolls panels.
    #[default]
    Off,
    /// The wheel steps the focused number field under the pointer.
    On,
}

impl WheelSteps {
    /// Whether the wheel steps fields.
    pub fn is_on(self) -> bool {
        matches!(self, Self::On)
    }
}

/// The trackpad points a field has scrolled that have not made a whole notch yet.
///
/// One lives with each number field: a scroll smaller than [`POINTS_PER_STEP`] is carried to
/// the next event rather than dropped, so slow scrolling still steps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FieldWheel {
    /// Points carried since the last whole notch.
    points: f32,
}

impl FieldWheel {
    /// A wheel with nothing carried.
    pub fn new() -> Self {
        Self::default()
    }

    /// What the scroll this frame steps the field by: `small` a notch, `big` with Shift;
    /// `None` when it doesn't step it.
    ///
    /// While the preference is on, the scroll is the field's: the panel under it does not
    /// move, even when the scroll was too small for a whole notch.
    pub fn step(
        &mut self,
        preference: WheelSteps,
        wheels: impl IntoIterator<Item = Wheel>,
        small: f64,
        big: f64,
    ) -> Option<f64> {
        if !preference.is_on() {
            return None;
        }
        let mut by = 0.0;
        for wheel in wheels {
            // A non-finite delta is not a scroll: it would make `by` NaN (which
            // `!= 0.0`) and poison the carried points for every later event.
            if !wheel.delta.is_finite() {
                continue;
            }
            let notches = match wheel.unit {
                WheelUnit::Notch => wheel.delta.signum(),
                WheelUnit::Point => {
                    self.points += wheel.delta;
                    let whole = (self.points / POINTS_PER_STEP).trunc();
                    self.points -= whole * POINTS_PER_STEP;
                    whole
                }
            };
            by += f64::from(notches)
                * match wheel.precision {
                    Precision::Small => small,
                    Precision::Big => big,
                };
        }
        (by != 0.0).then_some(by)
    }
}

#[cfg(test)]
mod tests {
    use super::{FieldWheel, Precision, Wheel, WheelSteps, WheelUnit, POINTS_PER_STEP};

    /// A scroll of `delta`, in `unit`, without Shift.
    fn wheel(delta: f32, unit: WheelUnit) -> Wheel {
        Wheel {
            delta,
            unit,
            precision: Precision::Small,
        }
    }

    /// A mouse wheel turned `delta` notches.
    fn notch(delta: f32) -> Wheel {
        wheel(delta, WheelUnit::Notch)
    }

    /// A trackpad scrolled `delta` points.
    fn points(delta: f32) -> Wheel {
        wheel(delta, WheelUnit::Point)
    }

    const SMALL: f64 = 1.0;
    const BIG: f64 = 10.0;

    #[test]
    fn the_wheel_is_off_by_default() {
        assert!(!WheelSteps::default().is_on());
        let mut field = FieldWheel::new();
        assert_eq!(field.step(WheelSteps::Off, [notch(1.0)], SMALL, BIG), None);
    }

    #[test]
    fn a_notch_steps_whatever_its_size_and_the_sign_says_which_way() {
        let mut field = FieldWheel::new();
        assert_eq!(
            field.step(WheelSteps::On, [notch(0.2)], SMALL, BIG),
            Some(SMALL)
        );
        assert_eq!(
            field.step(WheelSteps::On, [notch(5.0)], SMALL, BIG),
            Some(SMALL),
            "a notch is a notch"
        );
        assert_eq!(
            field.step(WheelSteps::On, [notch(-5.0)], SMALL, BIG),
            Some(-SMALL),
            "down takes away"
        );
    }

    #[test]
    fn shift_takes_the_big_step() {
        let mut field = FieldWheel::new();
        let shifted = Wheel {
            precision: Precision::Big,
            ..notch(1.0)
        };
        let by = field
            .step(WheelSteps::On, [shifted], SMALL, BIG)
            .expect("Shift steps");
        assert_eq!(by, BIG);
        assert!(by > SMALL);
    }

    #[test]
    fn a_trackpad_carries_points_until_a_whole_notch() {
        let mut field = FieldWheel::new();
        let almost = POINTS_PER_STEP - 1.0;
        assert_eq!(
            field.step(WheelSteps::On, [points(almost)], SMALL, BIG),
            None,
            "not enough yet"
        );
        assert_eq!(
            field.step(WheelSteps::On, [points(1.0)], SMALL, BIG),
            Some(SMALL),
            "the carried points made the notch"
        );
        assert_eq!(
            field.step(WheelSteps::On, [points(POINTS_PER_STEP * 2.0)], SMALL, BIG),
            Some(2.0 * SMALL)
        );
    }

    #[test]
    fn a_scroll_while_off_carries_nothing() {
        let mut field = FieldWheel::new();
        let half = POINTS_PER_STEP / 2.0;
        assert_eq!(
            field.step(WheelSteps::Off, [points(half)], SMALL, BIG),
            None
        );
        assert_eq!(
            field.step(WheelSteps::On, [points(half)], SMALL, BIG),
            None,
            "the scroll made while off was dropped"
        );
        assert_eq!(
            field.step(WheelSteps::On, [points(half)], SMALL, BIG),
            Some(SMALL)
        );
    }

    #[test]
    fn each_field_carries_its_own_points() {
        let mut width = FieldWheel::new();
        let mut height = FieldWheel::new();
        let half = POINTS_PER_STEP / 2.0;
        assert_eq!(width.step(WheelSteps::On, [points(half)], SMALL, BIG), None);
        assert_eq!(
            height.step(WheelSteps::On, [points(half)], SMALL, BIG),
            None,
            "another field shared the points"
        );
        assert_eq!(
            width.step(WheelSteps::On, [points(half)], SMALL, BIG),
            Some(SMALL)
        );
    }

    #[test]
    fn a_frames_events_add_up() {
        let mut field = FieldWheel::new();
        assert_eq!(
            field.step(WheelSteps::On, [notch(1.0), notch(1.0)], SMALL, BIG),
            Some(2.0 * SMALL)
        );
        assert_eq!(
            field.step(WheelSteps::On, [notch(1.0), notch(-1.0)], SMALL, BIG),
            None,
            "a notch each way cancels"
        );
    }

    #[test]
    fn a_non_finite_scroll_steps_nothing_and_carries_nothing() {
        let mut field = FieldWheel::new();
        assert_eq!(
            field.step(WheelSteps::On, [points(f32::NAN)], SMALL, BIG),
            None
        );
        assert_eq!(
            field.step(WheelSteps::On, [notch(f32::INFINITY)], SMALL, BIG),
            None
        );
        // The bad events left nothing behind: a real half-notch still needs a
        // whole one.
        let half = POINTS_PER_STEP / 2.0;
        assert_eq!(field.step(WheelSteps::On, [points(half)], SMALL, BIG), None);
        assert_eq!(
            field.step(WheelSteps::On, [points(half)], SMALL, BIG),
            Some(SMALL)
        );
    }

    #[test]
    fn a_sideways_wheel_uses_the_horizontal_delta() {
        let unit = WheelUnit::Notch;
        let precision = Precision::Small;
        assert_eq!(Wheel::new(1.0, 2.0, unit, precision).delta, 2.0);
        assert_eq!(
            Wheel::new(1.0, 0.0, unit, precision).delta,
            1.0,
            "Shift turns a wheel sideways on some systems"
        );
    }
}
