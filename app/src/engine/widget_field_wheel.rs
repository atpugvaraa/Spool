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

