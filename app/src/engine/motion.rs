//! Motion: the easing curves and the timeline model behind the editor's motion.
//!
//! Ported from figcraft's `ui-egui/src/motion/*`. Slice in progress.
//!
//! An [`Ease`] maps normalised segment time `t` in `0..=1` to normalised progress (0 at the
//! start value, 1 at the end value). Back and spring curves may leave `0..=1` in between; every
//! curve is exactly 0 at `t = 0` and 1 at `t = 1`.
//!
//! The timeline model: a [`Track`] of [`Keyframe`]s, the [`Segment`]s between them (each eased by
//! its starting keyframe's [`Ease`]), the [`Playback`] transport (playhead, duration, loop mode)
//! and the [`TimeAxis`] time <-> x mapping with zoom. [`TimelineView`] draws all of it as a plain
//! GPUI element: the ruler, one lane per track, the keyframes, the eased segments, the playhead
//! and the row labels. It is read-only; scrub and zoom gestures are a later unit, as is mounting
//! it in the panel.

use std::rc::Rc;

use gpui::{
    canvas, div, point, px, rgb, size, App, Bounds, Corners, Edges, Hsla, InteractiveElement,
    IntoElement, PaintQuad, ParentElement, PathBuilder, Pixels, Point as GPoint, SharedString,
    Styled, TextAlign, TextRun, Window,
};

use crate::theme;

/// Elasticity of the default custom spring.
pub const DEFAULT_ELASTICITY: f32 = 0.25;

/// Usable elasticity: 0 is (near) critically damped, 1.2 is as bouncy as the mapping allows.
pub const ELASTICITY_RANGE: (f32, f32) = (0.0, 1.2);

/// y(t) of the unit cubic bezier through (0,0), (x1,y1), (x2,y2), (1,1), i.e. CSS `cubic-bezier`.
pub fn cubic_bezier(c: [f32; 4], t: f32) -> f32 {
    let [x1, y1, x2, y2] = c;
    let (x1, x2) = (x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
    if !t.is_finite() {
        return 0.0;
    }
    let t = t.clamp(0.0, 1.0);
    if t == 0.0 || t == 1.0 {
        return t;
    }
    let sample = |p1: f32, p2: f32, s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * s * p1 + 3.0 * u * s * s * p2 + s * s * s
    };
    let dx = |s: f32| {
        let u = 1.0 - s;
        3.0 * u * u * x1 + 6.0 * u * s * (x2 - x1) + 3.0 * s * s * (1.0 - x2)
    };
    let mut s = t;
    for _ in 0..8 {
        let err = sample(x1, x2, s) - t;
        if err.abs() < 1e-6 {
            return sample(y1, y2, s);
        }
        let d = dx(s);
        if d.abs() < 1e-6 {
            break;
        }
        s -= err / d;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    s = t;
    for _ in 0..40 {
        let x = sample(x1, x2, s);
        if (x - t).abs() < 1e-6 {
            break;
        }
        if x < t {
            lo = s;
        } else {
            hi = s;
        }
        s = (lo + hi) / 2.0;
    }
    sample(y1, y2, s)
}

/// Step response of a damped spring (starts at 0, rests at 1) in normalised units.
pub fn spring_step(zeta: f32, w0: f32, tau: f32) -> f32 {
    if zeta < 1.0 - 1e-4 {
        let wd = w0 * (1.0 - zeta * zeta).sqrt();
        let a = zeta * w0;
        1.0 - (-a * tau).exp() * ((wd * tau).cos() + a / wd * (wd * tau).sin())
    } else if zeta <= 1.0 + 1e-4 {
        1.0 - (-w0 * tau).exp() * (1.0 + w0 * tau)
    } else {
        let s = (zeta * zeta - 1.0).sqrt();
        let (r1, r2) = (-w0 * (zeta - s), -w0 * (zeta + s));
        1.0 - (r2 * (r1 * tau).exp() - r1 * (r2 * tau).exp()) / (r2 - r1)
    }
}

fn spring_params(mass: f32, stiffness: f32, damping: f32) -> (f32, f32) {
    let (m, k, c) = (mass.max(0.01), stiffness.max(0.01), damping.max(0.0));
    (c / (2.0 * (k * m).sqrt()), (k / m).sqrt())
}

/// Seconds a mass/stiffness/damping spring needs to settle (envelope below 0.1%), capped at 4s.
pub fn spring_settle_secs(mass: f32, stiffness: f32, damping: f32) -> f32 {
    let (zeta, w0) = spring_params(mass, stiffness, damping);
    let rate = if zeta < 1.0 {
        zeta * w0
    } else {
        w0 * (zeta - (zeta * zeta - 1.0).sqrt())
    };
    if rate <= 1e-3 {
        return 4.0;
    }
    (6.9 / rate).clamp(0.1, 4.0)
}

/// Spring step response at time `tau` seconds (starts at 0, settles at 1).
pub fn spring_at(mass: f32, stiffness: f32, damping: f32, tau: f32) -> f32 {
    let (zeta, w0) = spring_params(mass, stiffness, damping);
    spring_step(zeta, w0, tau)
}

/// Settle threshold: a spring counts as settled once it is within 0.1% of its target.
pub const SPRING_SETTLE_EPS: f32 = 0.001;

/// `K = −ln(SPRING_SETTLE_EPS)` = 6.9078, the constant of the elasticity → frequency mapping.
pub const SPRING_SETTLE_K: f32 = 6.907_755;

/// Lowest damping ratio the mapping reaches (elasticity 1.2 and above).
const ZETA_MIN: f32 = 0.03;
/// Highest damping ratio the mapping reaches (elasticity 0), just short of critical damping.
const ZETA_MAX: f32 = 0.9999;

/// Damping ratio of an elasticity: `ζ = clamp(1 − e, 0.03, 0.9999)`.
pub fn spring_damping_ratio(elasticity: f32) -> f32 {
    let e = if elasticity.is_finite() {
        elasticity.clamp(ELASTICITY_RANGE.0, ELASTICITY_RANGE.1)
    } else {
        DEFAULT_ELASTICITY
    };
    (1.0 - e).clamp(ZETA_MIN, ZETA_MAX)
}

/// How the settle envelope bounds the oscillation, and so how `ω₀` is recovered from it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpringAlgorithm {
    /// The triangle inequality's loose bound on `|cos + B sin|`, i.e. `1 + B` with
    /// `B = ζ/√(1−ζ²)`. Never underestimates the envelope, so the settled frequency comes out
    /// a little high and the curve finishes early.
    #[default]
    Envelope,
    /// The auxiliary-angle amplitude `1/√(1−ζ²)` — the peak the oscillation can actually reach —
    /// so `ω₀` is the exact frequency of a spring that has decayed to the settle epsilon at the
    /// end of the segment.
    Tight,
}

/// Natural frequency of an elasticity under `algorithm`, in units of 1 / settle duration:
/// `Envelope` → `ω₀ = (K + ln(1 + ζ/√(1−ζ²))) / ζ`; `Tight` → `ω₀ = (K − ½ln(1−ζ²)) / ζ`.
pub fn spring_angular_frequency(elasticity: f32, algorithm: SpringAlgorithm) -> f32 {
    let z = spring_damping_ratio(elasticity);
    let root = (1.0 - z * z).max(1e-6).sqrt();
    let ln = match algorithm {
        SpringAlgorithm::Envelope => (1.0 + z / root).ln(),
        // ½·ln(1/(1−ζ²)) = −½·ln(1−ζ²).
        SpringAlgorithm::Tight => -0.5 * (1.0 - z * z).max(1e-6).ln(),
    };
    (SPRING_SETTLE_K + ln) / z
}

/// `(stiffness, damping)` of an elasticity at `mass`: `k = mass·ω₀²`, `c = 2·mass·ζ·ω₀`.
pub fn spring_stiffness_damping(
    elasticity: f32,
    mass: f32,
    algorithm: SpringAlgorithm,
) -> (f32, f32) {
    let m = if mass.is_finite() && mass > 0.0 {
        mass
    } else {
        1.0
    };
    let (z, w0) = (
        spring_damping_ratio(elasticity),
        spring_angular_frequency(elasticity, algorithm),
    );
    (m * w0 * w0, 2.0 * m * z * w0)
}

/// Height of the first overshoot peak, as a fraction of the travel (0 without overshoot).
pub fn spring_overshoot(elasticity: f32) -> f32 {
    let z = spring_damping_ratio(elasticity);
    if z >= 1.0 {
        return 0.0;
    }
    (-std::f32::consts::PI * z / (1.0 - z * z).sqrt()).exp()
}

/// Spring response: progress at `t`, the fraction of the settle duration. The curve is the
/// closed-form step response of the mass/stiffness/damping triple the mapping derives from `e`.
pub fn spring_unit_response(elasticity: f32, algorithm: SpringAlgorithm, t: f32) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    let t = t.clamp(0.0, 1.0);
    if t == 0.0 || t == 1.0 {
        return t;
    }
    let (z, w0) = (
        spring_damping_ratio(elasticity),
        spring_angular_frequency(elasticity, algorithm),
    );
    let y = spring_step(z, w0, t);
    // The response ends a hair short of 1 (that is what "settled to 0.1%" means); straighten the
    // residual so the segment lands exactly on the next keyframe.
    let end = spring_step(z, w0, 1.0);
    y + (1.0 - end) * t
}

/// Easing of one keyframe segment or clip.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Ease {
    /// Keep the start value until the next keyframe, then jump (stepped).
    Hold,
    #[default]
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    EaseInBack,
    EaseOutBack,
    EaseInOutBack,
    /// CSS-style control points `[x1, y1, x2, y2]`; x values are clamped to 0..=1.
    CustomBezier([f32; 4]),
    SpringGentle,
    SpringQuick,
    SpringBouncy,
    SpringSlow,
    /// Duration-based spring: runs for exactly the segment; `elasticity` in
    /// [`ELASTICITY_RANGE`], the single knob the editor exposes.
    CustomSpring {
        elasticity: f32,
        /// Which settle envelope recovers the frequency (the loose bound, or the tight one).
        algorithm: SpringAlgorithm,
        /// Mass the stiffness and damping are expressed against; 1 by default, the value the
        /// elasticity mapping is calibrated at.
        mass: f32,
    },
}

/// Default mass of a spring: the mapping's calibration point.
pub fn unit_mass() -> f32 {
    1.0
}

/// Which tab of the easing editor a curve belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EaseFamily {
    Hold,
    Curve,
    Spring,
}

impl Ease {
    /// Presets in dropdown order (no custom entries).
    pub const PRESETS: [(&'static str, Ease); 12] = [
        ("Hold", Ease::Hold),
        ("Linear", Ease::Linear),
        ("Ease in", Ease::EaseIn),
        ("Ease out", Ease::EaseOut),
        ("Ease in and out", Ease::EaseInOut),
        ("Ease in back", Ease::EaseInBack),
        ("Ease out back", Ease::EaseOutBack),
        ("Ease in and out back", Ease::EaseInOutBack),
        ("Gentle", Ease::SpringGentle),
        ("Quick", Ease::SpringQuick),
        ("Bouncy", Ease::SpringBouncy),
        ("Slow", Ease::SpringSlow),
    ];

    pub fn bezier(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Ease::CustomBezier([x1.clamp(0.0, 1.0), y1, x2.clamp(0.0, 1.0), y2])
    }

    pub fn spring(elasticity: f32) -> Self {
        Ease::spring_with(elasticity, SpringAlgorithm::Envelope, unit_mass())
    }

    /// A spring with the settle envelope and mass spelled out.
    pub fn spring_with(elasticity: f32, algorithm: SpringAlgorithm, mass: f32) -> Self {
        let e = if elasticity.is_finite() {
            elasticity.clamp(ELASTICITY_RANGE.0, ELASTICITY_RANGE.1)
        } else {
            DEFAULT_ELASTICITY
        };
        let m = if mass.is_finite() && mass > 0.0 {
            mass
        } else {
            unit_mass()
        };
        Ease::CustomSpring {
            elasticity: e,
            algorithm,
            mass: m,
        }
    }

    pub fn is_linear(&self) -> bool {
        matches!(self, Ease::Linear)
    }

    pub fn family(&self) -> EaseFamily {
        match self {
            Ease::Hold => EaseFamily::Hold,
            Ease::SpringGentle
            | Ease::SpringQuick
            | Ease::SpringBouncy
            | Ease::SpringSlow
            | Ease::CustomSpring { .. } => EaseFamily::Spring,
            _ => EaseFamily::Curve,
        }
    }

    pub fn is_spring(&self) -> bool {
        self.family() == EaseFamily::Spring
    }

    /// Control points `[x1, y1, x2, y2]` of every bezier-based curve; `None` for Hold and springs.
    pub fn control_points(&self) -> Option<[f32; 4]> {
        Some(match self {
            Ease::Linear => [0.0, 0.0, 1.0, 1.0],
            Ease::EaseIn => [0.42, 0.0, 1.0, 1.0],
            Ease::EaseOut => [0.0, 0.0, 0.58, 1.0],
            Ease::EaseInOut => [0.42, 0.0, 0.58, 1.0],
            Ease::EaseInBack => [0.3, -0.05, 0.7, -0.5],
            Ease::EaseOutBack => [0.45, 1.45, 0.8, 1.0],
            Ease::EaseInOutBack => [0.7, -0.4, 0.4, 1.4],
            Ease::CustomBezier(c) => *c,
            _ => return None,
        })
    }

    /// Elasticity of every spring (presets included); `None` for non-springs.
    pub fn elasticity(&self) -> Option<f32> {
        match self {
            Ease::SpringGentle => Some(0.25),
            Ease::SpringQuick => Some(0.42),
            Ease::SpringBouncy => Some(0.7),
            Ease::SpringSlow => Some(0.0),
            Ease::CustomSpring { elasticity, .. } => Some(*elasticity),
            _ => None,
        }
    }

    /// Settle envelope of every spring; `None` for non-springs.
    pub fn spring_algorithm(&self) -> Option<SpringAlgorithm> {
        match self {
            Ease::SpringGentle | Ease::SpringQuick | Ease::SpringBouncy | Ease::SpringSlow => {
                Some(SpringAlgorithm::Envelope)
            }
            Ease::CustomSpring { algorithm, .. } => Some(*algorithm),
            _ => None,
        }
    }

    /// Mass every spring's stiffness and damping are expressed against; `None` for non-springs.
    pub fn mass(&self) -> Option<f32> {
        match self {
            Ease::SpringGentle | Ease::SpringQuick | Ease::SpringBouncy | Ease::SpringSlow => {
                Some(unit_mass())
            }
            Ease::CustomSpring { mass, .. } => Some(*mass),
            _ => None,
        }
    }

    /// Name shown in the preset dropdown.
    pub fn name(&self) -> &'static str {
        if let Some((n, _)) = Self::PRESETS.iter().find(|(_, p)| p == self) {
            return n;
        }
        match self {
            Ease::CustomBezier(_) => "Custom bezier",
            Ease::CustomSpring { .. } => "Custom spring",
            _ => "Custom",
        }
    }

    /// The same curve as an editable custom curve.
    pub fn to_custom(&self) -> Ease {
        if let Some(c) = self.control_points() {
            Ease::CustomBezier(c)
        } else if let Some(b) = self.elasticity() {
            Ease::spring_with(
                b,
                self.spring_algorithm().unwrap_or_default(),
                self.mass().unwrap_or_else(unit_mass),
            )
        } else {
            *self
        }
    }

    /// The curve with its parameters clamped to usable ranges.
    pub fn sanitized(&self) -> Ease {
        match self {
            Ease::CustomBezier(c) => {
                let f = |v: f32, d: f32| if v.is_finite() { v } else { d };
                Ease::bezier(f(c[0], 0.0), f(c[1], 0.0), f(c[2], 1.0), f(c[3], 1.0))
            }
            Ease::CustomSpring {
                elasticity,
                algorithm,
                mass,
            } => {
                let e = if elasticity.is_finite() {
                    elasticity.clamp(ELASTICITY_RANGE.0, ELASTICITY_RANGE.1)
                } else {
                    DEFAULT_ELASTICITY
                };
                let m = if mass.is_finite() && *mass > 0.0 {
                    *mass
                } else {
                    unit_mass()
                };
                Ease::CustomSpring {
                    elasticity: e,
                    algorithm: *algorithm,
                    mass: m,
                }
            }
            e => *e,
        }
    }

    /// Eased progress for linear segment progress `t` (clamped to 0..=1).
    pub fn ease(&self, t: f32) -> f32 {
        if !t.is_finite() {
            return 0.0;
        }
        let t = t.clamp(0.0, 1.0);
        match self {
            Ease::Hold => {
                if t >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
            Ease::Linear => t,
            e => match (e.control_points(), e.elasticity()) {
                (Some(c), _) => cubic_bezier(c, t),
                (None, Some(b)) => {
                    spring_unit_response(b, e.spring_algorithm().unwrap_or_default(), t)
                }
                (None, None) => t,
            },
        }
    }

    /// `n + 1` points `[t, ease(t)]` for `t = 0, 1/n .. 1`, for drawing the graph.
    pub fn sample(&self, n: usize) -> Vec<[f32; 2]> {
        let n = n.max(1);
        let mut out: Vec<[f32; 2]> = (0..=n)
            .map(|i| i as f32 / n as f32)
            .map(|t| [t, self.ease(t)])
            .collect();
        if matches!(self, Ease::Hold) {
            let last = out.len() - 1;
            out.insert(last, [1.0, 0.0]);
        }
        out
    }

    /// Vertical extent `(min, max)` of the curve, always including 0 and 1.
    pub fn value_range(&self) -> (f32, f32) {
        self.sample(100)
            .iter()
            .fold((0.0f32, 1.0f32), |(lo, hi), p| (lo.min(p[1]), hi.max(p[1])))
    }
}

/// Timeline time in milliseconds. Keyframes store whole milliseconds; the playhead is a float so
/// playback and scrubbing stay continuous between frames.
pub type TimeMs = f64;

/// One keyframe: a value at a time, plus the easing of the segment that *starts* here.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Keyframe {
    /// Position on the timeline in milliseconds.
    pub time_ms: u32,
    /// The channel's value at that time.
    pub value: f32,
    /// Easing from this keyframe to the next; the last keyframe's easing is never used.
    pub easing: Ease,
}

impl Keyframe {
    pub fn new(time_ms: u32, value: f32) -> Self {
        Self {
            time_ms,
            value,
            easing: Ease::Linear,
        }
    }

    /// The same keyframe with another easing for the segment it starts.
    pub fn with_easing(self, easing: Ease) -> Self {
        Self { easing, ..self }
    }
}

/// All keyframes of one animated channel, sorted by time with unique times.
///
/// A track holds one scalar channel: a vec2 or colour property is several tracks, one per
/// component. Values are finite; [`Track::set_key`] refuses the rest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    keys: Vec<Keyframe>,
}

impl Track {
    pub fn new() -> Self {
        Self::default()
    }

    /// A track of `keys`, normalised: sorted by time, the last of any keys sharing a time kept.
    pub fn from_keys(keys: impl IntoIterator<Item = Keyframe>) -> Self {
        let mut track = Self {
            keys: keys.into_iter().collect(),
        };
        track.normalize();
        track
    }

    /// Sorts by time, keeps the last of keys sharing a time, and drops non-finite values.
    pub fn normalize(&mut self) {
        self.keys.retain(|k| k.value.is_finite());
        self.keys.sort_by_key(|k| k.time_ms);
        let mut out: Vec<Keyframe> = Vec::with_capacity(self.keys.len());
        for k in self.keys.drain(..) {
            match out.last_mut() {
                Some(last) if last.time_ms == k.time_ms => *last = k,
                _ => out.push(k),
            }
        }
        self.keys = out;
    }

    pub fn keys(&self) -> &[Keyframe] {
        &self.keys
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn start_ms(&self) -> Option<u32> {
        self.keys.first().map(|k| k.time_ms)
    }

    pub fn end_ms(&self) -> Option<u32> {
        self.keys.last().map(|k| k.time_ms)
    }

    /// Content length: the time of the last keyframe, 0 for an empty track.
    pub fn duration_ms(&self) -> u32 {
        self.end_ms().unwrap_or(0)
    }

    pub fn key_index(&self, time_ms: u32) -> Option<usize> {
        self.keys.binary_search_by_key(&time_ms, |k| k.time_ms).ok()
    }

    pub fn key_at(&self, time_ms: u32) -> Option<&Keyframe> {
        self.key_index(time_ms).map(|i| &self.keys[i])
    }

    /// Inserts `key`, replacing the keyframe at the same time. A non-finite value is ignored, so
    /// a track only ever holds finite values.
    pub fn set_key(&mut self, key: Keyframe) {
        if !key.value.is_finite() {
            return;
        }
        match self.keys.binary_search_by_key(&key.time_ms, |k| k.time_ms) {
            Ok(i) => self.keys[i] = key,
            Err(i) => self.keys.insert(i, key),
        }
    }

    pub fn remove_key(&mut self, time_ms: u32) -> Option<Keyframe> {
        self.key_index(time_ms).map(|i| self.keys.remove(i))
    }

    /// Index of the keyframe starting the segment that contains `t_ms`; `None` before the first
    /// key. At a keyframe's exact time, the segment it starts is the one returned.
    pub fn segment_start(&self, t_ms: TimeMs) -> Option<usize> {
        let n = self.keys.partition_point(|k| (k.time_ms as f64) <= t_ms);
        n.checked_sub(1)
    }

    /// The segment starting at keyframe `index`; `None` at the last keyframe.
    pub fn segment(&self, index: usize) -> Option<Segment<'_>> {
        let start = self.keys.get(index)?;
        let end = self.keys.get(index + 1)?;
        Some(Segment { index, start, end })
    }

    /// Every segment, in time order.
    pub fn segments(&self) -> impl Iterator<Item = Segment<'_>> {
        let keys = self.keys.as_slice();
        (0..keys.len().saturating_sub(1)).map(move |index| Segment {
            index,
            start: &keys[index],
            end: &keys[index + 1],
        })
    }

    /// The segment that contains `t_ms`; `None` before the first key and at or after the last.
    pub fn segment_at(&self, t_ms: TimeMs) -> Option<Segment<'_>> {
        self.segment_start(t_ms).and_then(|i| self.segment(i))
    }

    /// Keyframed value at `t_ms`: the first value before the first key, the last value after the
    /// last key, eased interpolation in between. `None` for an empty track.
    pub fn value_at(&self, t_ms: TimeMs) -> Option<f32> {
        let first = self.keys.first()?;
        let Some(i) = self.segment_start(t_ms) else {
            return Some(first.value);
        };
        let a = &self.keys[i];
        let Some(b) = self.keys.get(i + 1) else {
            return Some(a.value);
        };
        // Keys are sorted by construction, but saturate instead of letting a malformed pair
        // overflow, and hold the start value when two keys share a time instead of dividing by 0.
        let span = b.time_ms.saturating_sub(a.time_ms) as f32;
        if span <= 0.0 {
            return Some(a.value);
        }
        let p = a.easing.ease((t_ms - a.time_ms as f64) as f32 / span);
        Some(a.value + (b.value - a.value) * p)
    }
}

/// Content length of a set of tracks: the latest keyframe across them, 0 when all are empty.
pub fn content_duration_ms(tracks: &[Track]) -> u32 {
    tracks.iter().map(Track::duration_ms).max().unwrap_or(0)
}

/// Two consecutive keyframes: the span one easing runs across.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment<'a> {
    /// Index of the starting keyframe in its track.
    pub index: usize,
    pub start: &'a Keyframe,
    pub end: &'a Keyframe,
}

impl Segment<'_> {
    /// The segment's time range in ms, `(start, end)`.
    pub fn range_ms(&self) -> (u32, u32) {
        (self.start.time_ms, self.end.time_ms)
    }

    pub fn span_ms(&self) -> u32 {
        self.end.time_ms.saturating_sub(self.start.time_ms)
    }

    /// The easing of the segment: the one stored on its starting keyframe.
    pub fn easing(&self) -> Ease {
        self.start.easing
    }

    /// Linear progress of `t_ms` across the segment, clamped to `0..=1`.
    pub fn progress(&self, t_ms: TimeMs) -> f32 {
        let span = self.span_ms();
        if span == 0 {
            return 1.0;
        }
        (((t_ms - self.start.time_ms as f64) / span as f64) as f32).clamp(0.0, 1.0)
    }

    /// Eased value at `t_ms`.
    pub fn value_at(&self, t_ms: TimeMs) -> f32 {
        let p = self.easing().ease(self.progress(t_ms));
        self.start.value + (self.end.value - self.start.value) * p
    }
}

/// How playback treats the end of the timeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoopMode {
    /// Stop at the end and pause.
    #[default]
    Once,
    /// Wrap back to the start and keep playing.
    Loop,
}

/// The playhead and the transport: where time is, how long the timeline is, and whether it runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Playback {
    time_ms: TimeMs,
    duration_ms: u32,
    playing: bool,
    loop_mode: LoopMode,
}

impl Playback {
    pub fn new(duration_ms: u32) -> Self {
        Self {
            time_ms: 0.0,
            duration_ms,
            playing: false,
            loop_mode: LoopMode::Once,
        }
    }

    pub fn time_ms(&self) -> TimeMs {
        self.time_ms
    }

    pub fn duration_ms(&self) -> u32 {
        self.duration_ms
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn loop_mode(&self) -> LoopMode {
        self.loop_mode
    }

    /// Sets the timeline length, pulling the playhead inside it.
    pub fn set_duration(&mut self, duration_ms: u32) {
        self.duration_ms = duration_ms;
        self.seek(self.time_ms);
    }

    pub fn set_loop_mode(&mut self, mode: LoopMode) {
        self.loop_mode = mode;
    }

    /// Moves the playhead to `t_ms`, clamped to `0..=duration`.
    pub fn seek(&mut self, t_ms: TimeMs) {
        let t = if t_ms.is_finite() { t_ms } else { 0.0 };
        self.time_ms = t.clamp(0.0, self.duration_ms as f64);
    }

    pub fn play(&mut self) {
        self.playing = true;
    }

    pub fn pause(&mut self) {
        self.playing = false;
    }

    pub fn toggle(&mut self) {
        self.playing = !self.playing;
    }

    /// Position along the timeline, `0..=1`; 0 for an empty timeline.
    pub fn progress(&self) -> f32 {
        if self.duration_ms == 0 {
            return 0.0;
        }
        ((self.time_ms / self.duration_ms as f64) as f32).clamp(0.0, 1.0)
    }

    /// Advances the playhead by `dt_ms` while playing: wraps under [`LoopMode::Loop`], stops at
    /// the end under [`LoopMode::Once`]. Returns whether the playhead moved.
    pub fn advance(&mut self, dt_ms: TimeMs) -> bool {
        if !self.playing || !dt_ms.is_finite() || dt_ms <= 0.0 {
            return false;
        }
        let duration = self.duration_ms as f64;
        if duration <= 0.0 {
            self.playing = false;
            return false;
        }
        let before = self.time_ms;
        let mut t = self.time_ms + dt_ms;
        if t >= duration {
            match self.loop_mode {
                LoopMode::Loop => t %= duration,
                LoopMode::Once => {
                    t = duration;
                    self.playing = false;
                }
            }
        }
        self.time_ms = t;
        self.time_ms != before
    }
}

/// The horizontal time scale of the timeline lane: points per millisecond, zoom and scroll.
///
/// `x = origin_x + t · pt_per_ms − scroll_x`, where `pt_per_ms = base_pt_per_ms · zoom`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeAxis {
    origin_x: f32,
    base_pt_per_ms: f32,
    zoom: f32,
    scroll_x: f32,
}

impl TimeAxis {
    pub const MIN_ZOOM: f32 = 0.05;
    pub const MAX_ZOOM: f32 = 64.0;

    /// An axis starting at `origin_x` with `base_pt_per_ms` at zoom 1.
    pub fn new(origin_x: f32, base_pt_per_ms: f32) -> Self {
        let origin = if origin_x.is_finite() { origin_x } else { 0.0 };
        let base = if base_pt_per_ms.is_finite() && base_pt_per_ms > 0.0 {
            base_pt_per_ms
        } else {
            1.0
        };
        Self {
            origin_x: origin,
            base_pt_per_ms: base,
            zoom: 1.0,
            scroll_x: 0.0,
        }
    }

    /// The axis that fits `duration_ms` into `width` points, at zoom 1.
    pub fn fitted(origin_x: f32, width: f32, duration_ms: u32) -> Self {
        let width = if width.is_finite() {
            width.max(1.0)
        } else {
            1.0
        };
        Self::new(origin_x, width / duration_ms.max(1) as f32)
    }

    pub fn origin_x(&self) -> f32 {
        self.origin_x
    }

    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn scroll_x(&self) -> f32 {
        self.scroll_x
    }

    pub fn pt_per_ms(&self) -> f32 {
        self.base_pt_per_ms * self.zoom
    }

    /// x of `t_ms` in points.
    pub fn x_of(&self, t_ms: TimeMs) -> f32 {
        self.origin_x + t_ms as f32 * self.pt_per_ms() - self.scroll_x
    }

    /// Time at `x` in ms; the inverse of [`TimeAxis::x_of`].
    pub fn time_of(&self, x: f32) -> TimeMs {
        ((x - self.origin_x + self.scroll_x) / self.pt_per_ms()) as f64
    }

    /// The same axis at `zoom`, clamped to [`TimeAxis::MIN_ZOOM`]..=[`TimeAxis::MAX_ZOOM`].
    pub fn with_zoom(mut self, zoom: f32) -> Self {
        self.zoom = Self::clamp_zoom(zoom);
        self
    }

    /// Zooms while keeping the time under `anchor_x` where it is on screen.
    pub fn zoom_around(&mut self, zoom: f32, anchor_x: f32) {
        let t = self.time_of(anchor_x);
        self.zoom = Self::clamp_zoom(zoom);
        self.scroll_x = self.origin_x + t as f32 * self.pt_per_ms() - anchor_x;
    }

    /// Scrolls so time zero sits `scroll_x` points left of the origin.
    pub fn scroll_to(&mut self, scroll_x: f32) {
        self.scroll_x = if scroll_x.is_finite() { scroll_x } else { 0.0 };
    }

    pub fn scroll_by(&mut self, dx: f32) {
        self.scroll_to(self.scroll_x + dx);
    }

    /// The times visible between `left` and `right` points, `(start, end)`.
    pub fn visible_range(&self, left: f32, right: f32) -> (TimeMs, TimeMs) {
        (self.time_of(left), self.time_of(right))
    }

    fn clamp_zoom(zoom: f32) -> f32 {
        if zoom.is_finite() {
            zoom.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM)
        } else {
            1.0
        }
    }
}

/// One easing the motion style menu offers for a selection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StyleEntry {
    /// The label shown for the entry.
    pub name: &'static str,
    /// The easing the entry applies.
    pub ease: Ease,
}

/// What the motion style menu offers a selection: the presets in menu order, which of them the
/// selection uses, and the name its Style row shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Styles {
    entries: Vec<StyleEntry>,
    /// Index in `entries` of the selection's easing, when it is exactly a preset.
    current: Option<usize>,
    /// Name of the selection's easing, for the dropdown label; `None` with no selection.
    linked: Option<&'static str>,
}

impl Styles {
    /// The entries the menu lists, in dropdown order.
    pub fn entries(&self) -> &[StyleEntry] {
        &self.entries
    }

    /// Index of the entry the selection uses, when its easing is exactly a preset.
    pub fn current(&self) -> Option<usize> {
        self.current
    }

    /// Name of the selection's easing, or `None` when nothing is selected.
    pub fn linked(&self) -> Option<&'static str> {
        self.linked
    }

    /// Whether the entry at `index` is the selection's, i.e. drawn checked.
    pub fn is_checked(&self, index: usize) -> bool {
        self.current == Some(index)
    }

    /// Whether the menu offers Detach: only when something is selected.
    pub fn can_detach(&self) -> bool {
        self.linked.is_some()
    }

    /// The command a menu pick runs; `None` for an out-of-range entry or a Detach with nothing
    /// selected.
    pub fn command(&self, pick: Pick) -> Option<MotionCommand> {
        match pick {
            Pick::Apply(index) => self
                .entries
                .get(index)
                .map(|e| MotionCommand::SetEase(e.ease)),
            Pick::Detach if self.can_detach() => Some(MotionCommand::Detach),
            Pick::Detach => None,
        }
    }
}

/// What the motion style menu picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    /// Apply the entry at this index.
    Apply(usize),
    /// Unlink the selection from its preset, keeping the curve.
    Detach,
}

/// The command a motion style pick runs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MotionCommand {
    /// Set the selection's easing to this curve.
    SetEase(Ease),
    /// Keep the curve but make it custom and editable.
    Detach,
}

/// The styles the menu offers a selection whose easing is `ease`: the presets, in menu order,
/// with the one the selection uses marked.
pub fn styles(ease: Option<Ease>) -> Styles {
    let entries: Vec<StyleEntry> = Ease::PRESETS
        .iter()
        .map(|&(name, ease)| StyleEntry { name, ease })
        .collect();
    let current = ease.and_then(|e| entries.iter().position(|entry| entry.ease == e));
    let linked = ease.map(|e| e.name());
    Styles {
        entries,
        current,
        linked,
    }
}

/// A style's name and family in words, for the screen reader.
pub fn summary(ease: Ease) -> String {
    let family = match ease.family() {
        EaseFamily::Hold => "hold",
        EaseFamily::Curve => "curve",
        EaseFamily::Spring => "spring",
    };
    format!("{} · {family}", ease.name())
}

/// The motion style menu's open state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StyleMenu {
    open: bool,
}

impl StyleMenu {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn open(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn toggle(&mut self) {
        self.open = !self.open;
    }

    /// Picks a row: a pick that runs a command closes the menu, and the command is returned for
    /// the caller to run.
    pub fn pick(&mut self, styles: &Styles, pick: Pick) -> Option<MotionCommand> {
        let command = styles.command(pick);
        if command.is_some() {
            self.close();
        }
        command
    }
}

/// A section of the Motion inspector, in the order the panel stacks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Transform,
    Layout,
    Appearance,
    Text,
    Gradient,
}

impl Section {
    /// Every section, in panel order.
    pub const ALL: [Section; 5] = [
        Section::Transform,
        Section::Layout,
        Section::Appearance,
        Section::Text,
        Section::Gradient,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Transform => "Transform",
            Section::Layout => "Layout",
            Section::Appearance => "Appearance",
            Section::Text => "Text",
            Section::Gradient => "Gradient",
        }
    }
}

/// One animatable property the Motion inspector shows.
///
/// A vector property has one scalar [`Track`] per component; a colour property is drawn as a
/// swatch field instead of a number field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnimProperty {
    Position,
    Scale,
    Rotation,
    Width,
    Height,
    Opacity,
    CornerRadius,
    FontSize,
    LineHeight,
    LetterSpacing,
    GradientStopPosition(u8),
    GradientStopColor(u8),
    GradientStart,
    GradientEnd,
    GradientWidth,
}

impl AnimProperty {
    /// The name a keyframe command takes for this property.
    pub fn name(self) -> &'static str {
        match self {
            AnimProperty::Position => "position",
            AnimProperty::Scale => "scale",
            AnimProperty::Rotation => "rotation",
            AnimProperty::Width => "width",
            AnimProperty::Height => "height",
            AnimProperty::Opacity => "opacity",
            AnimProperty::CornerRadius => "cornerRadius",
            AnimProperty::FontSize => "fontSize",
            AnimProperty::LineHeight => "lineHeight",
            AnimProperty::LetterSpacing => "letterSpacing",
            AnimProperty::GradientStopPosition(_) => "gradientStopPosition",
            AnimProperty::GradientStopColor(_) => "gradientStopColor",
            AnimProperty::GradientStart => "gradientStart",
            AnimProperty::GradientEnd => "gradientEnd",
            AnimProperty::GradientWidth => "gradientWidth",
        }
    }

    /// The label above the property's row.
    pub fn label(self) -> &'static str {
        match self {
            AnimProperty::Position => "Position",
            AnimProperty::Scale => "Scale",
            AnimProperty::Rotation => "Rotation",
            AnimProperty::Width => "Width",
            AnimProperty::Height => "Height",
            AnimProperty::Opacity => "Opacity",
            AnimProperty::CornerRadius => "Corner radius",
            AnimProperty::FontSize => "Font size",
            AnimProperty::LineHeight => "Line height",
            AnimProperty::LetterSpacing => "Letter spacing",
            AnimProperty::GradientStopPosition(_) | AnimProperty::GradientStopColor(_) => "Stop",
            AnimProperty::GradientStart => "Start",
            AnimProperty::GradientEnd => "End",
            AnimProperty::GradientWidth => "Width",
        }
    }

    /// The stop index a gradient stop property carries, for a "Stop N" label.
    pub fn stop(self) -> Option<u8> {
        match self {
            AnimProperty::GradientStopPosition(i) | AnimProperty::GradientStopColor(i) => Some(i),
            _ => None,
        }
    }

    /// The section the property's row sits in.
    pub fn section(self) -> Section {
        match self {
            AnimProperty::Position | AnimProperty::Scale | AnimProperty::Rotation => {
                Section::Transform
            }
            AnimProperty::Width | AnimProperty::Height => Section::Layout,
            AnimProperty::Opacity | AnimProperty::CornerRadius => Section::Appearance,
            AnimProperty::FontSize | AnimProperty::LineHeight | AnimProperty::LetterSpacing => {
                Section::Text
            }
            AnimProperty::GradientStopPosition(_)
            | AnimProperty::GradientStopColor(_)
            | AnimProperty::GradientStart
            | AnimProperty::GradientEnd
            | AnimProperty::GradientWidth => Section::Gradient,
        }
    }

    /// How many scalar tracks one value of this property holds.
    pub fn components(self) -> usize {
        match self {
            AnimProperty::Position
            | AnimProperty::Scale
            | AnimProperty::GradientStart
            | AnimProperty::GradientEnd
            | AnimProperty::GradientWidth => 2,
            _ => 1,
        }
    }

    /// The short text before a component's number.
    pub fn component_label(self, index: usize) -> &'static str {
        match self {
            AnimProperty::Position
            | AnimProperty::Scale
            | AnimProperty::GradientStart
            | AnimProperty::GradientEnd
            | AnimProperty::GradientWidth => {
                if index == 0 {
                    "X"
                } else {
                    "Y"
                }
            }
            AnimProperty::Rotation => "°",
            AnimProperty::Width => "W",
            AnimProperty::Height => "H",
            AnimProperty::Opacity => "%",
            AnimProperty::CornerRadius => "R",
            AnimProperty::FontSize => "px",
            AnimProperty::LineHeight | AnimProperty::LetterSpacing => "%",
            AnimProperty::GradientStopPosition(_) => "%",
            AnimProperty::GradientStopColor(_) => "",
        }
    }

    /// Whether the property is a colour, drawn as a swatch instead of a number.
    pub fn is_color(self) -> bool {
        matches!(self, AnimProperty::GradientStopColor(_))
    }

    /// Whether the property belongs to a gradient fill.
    pub fn is_gradient(self) -> bool {
        matches!(
            self,
            AnimProperty::GradientStopPosition(_)
                | AnimProperty::GradientStopColor(_)
                | AnimProperty::GradientStart
                | AnimProperty::GradientEnd
                | AnimProperty::GradientWidth
        )
    }

    /// The factor a stored scalar is shown with: a fraction as a percentage.
    pub fn display_factor(self) -> f64 {
        if self.is_gradient() || self == AnimProperty::Opacity {
            100.0
        } else {
            1.0
        }
    }

    /// The factor a stored vector part is shown with: only gradient handles are percentages.
    pub fn vector_factor(self) -> f64 {
        if self.is_gradient() {
            self.display_factor()
        } else {
            1.0
        }
    }

    /// The stored value a shown field value maps back to.
    pub fn stored(self, index: usize, shown: f64) -> f64 {
        let _ = index;
        let factor = if self.components() == 2 {
            self.vector_factor()
        } else {
            self.display_factor().max(1e-6)
        };
        shown / factor
    }
}

/// The factor a component's stored value is shown with.
fn component_factor(property: AnimProperty) -> f64 {
    if property.components() == 2 {
        property.vector_factor()
    } else {
        property.display_factor()
    }
}

/// What one field of the Motion inspector shows at the playhead.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldReading {
    value: Option<f64>,
    keyed: bool,
}

impl FieldReading {
    /// The value in display units; `None` when the field is mixed or unset.
    pub fn value(&self) -> Option<f64> {
        self.value
    }

    /// Whether the field has no single value to show.
    pub fn is_mixed(&self) -> bool {
        self.value.is_none()
    }

    /// Whether a keyframe sits at the playhead for this component.
    pub fn is_keyed(&self) -> bool {
        self.keyed
    }
}

/// Whether a property is keyed at a time, across its component tracks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyState {
    /// No component has a keyframe there.
    #[default]
    Unkeyed,
    /// Every component has one.
    Keyed,
    /// Only some components do.
    Mixed,
}

impl KeyState {
    /// Whether every component is keyed.
    pub fn has_key(self) -> bool {
        self == KeyState::Keyed
    }

    pub fn is_mixed(self) -> bool {
        self == KeyState::Mixed
    }
}

/// The diamond's state across a property's component tracks at `time_ms`.
pub fn key_state(tracks: &[Track], time_ms: u32) -> KeyState {
    let keyed = tracks
        .iter()
        .filter(|t| t.key_at(time_ms).is_some())
        .count();
    if keyed == 0 {
        KeyState::Unkeyed
    } else if keyed == tracks.len() {
        KeyState::Keyed
    } else {
        KeyState::Mixed
    }
}

/// An edit the Motion inspector makes at the playhead: exactly one per field or diamond edit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum InspectorCommand {
    /// Write a keyframe with this stored value.
    SetKey {
        property: AnimProperty,
        component: usize,
        time_ms: u32,
        value: f32,
    },
    /// Add a keyframe, taking the value the field shows.
    AddKey {
        property: AnimProperty,
        time_ms: u32,
    },
    /// Remove the keyframe at the time.
    RemoveKey {
        property: AnimProperty,
        time_ms: u32,
    },
}

impl InspectorCommand {
    pub fn property(self) -> AnimProperty {
        match self {
            InspectorCommand::SetKey { property, .. }
            | InspectorCommand::AddKey { property, .. }
            | InspectorCommand::RemoveKey { property, .. } => property,
        }
    }

    pub fn time_ms(self) -> u32 {
        match self {
            InspectorCommand::SetKey { time_ms, .. }
            | InspectorCommand::AddKey { time_ms, .. }
            | InspectorCommand::RemoveKey { time_ms, .. } => time_ms,
        }
    }
}

/// One row of a clip's timing settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipField {
    Duration,
    Delay,
    Easing,
    Direction,
    Iterations,
    Fill,
}

impl ClipField {
    /// Every row, in panel order.
    pub const ALL: [ClipField; 6] = [
        ClipField::Duration,
        ClipField::Delay,
        ClipField::Easing,
        ClipField::Direction,
        ClipField::Iterations,
        ClipField::Fill,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ClipField::Duration => "Duration",
            ClipField::Delay => "Delay",
            ClipField::Easing => "Easing",
            ClipField::Direction => "Direction",
            ClipField::Iterations => "Iterations",
            ClipField::Fill => "Fill",
        }
    }
}

/// Which way an iteration runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Normal,
    Reverse,
    Alternate,
    AlternateReverse,
}

impl Direction {
    pub const ALL: [Direction; 4] = [
        Direction::Normal,
        Direction::Reverse,
        Direction::Alternate,
        Direction::AlternateReverse,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Direction::Normal => "Normal",
            Direction::Reverse => "Reverse",
            Direction::Alternate => "Alternate",
            Direction::AlternateReverse => "Alternate reverse",
        }
    }

    /// The direction with this label, ignoring case.
    pub fn parse(text: &str) -> Option<Direction> {
        let text = text.trim();
        Direction::ALL
            .into_iter()
            .find(|direction| direction.label().eq_ignore_ascii_case(text))
    }
}

/// What a clip shows before and after the time it runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FillMode {
    #[default]
    None,
    Forwards,
    Backwards,
    Both,
}

impl FillMode {
    pub const ALL: [FillMode; 4] = [
        FillMode::None,
        FillMode::Forwards,
        FillMode::Backwards,
        FillMode::Both,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FillMode::None => "None",
            FillMode::Forwards => "Forwards",
            FillMode::Backwards => "Backwards",
            FillMode::Both => "Both",
        }
    }

    /// The fill mode with this label, ignoring case.
    pub fn parse(text: &str) -> Option<FillMode> {
        let text = text.trim();
        FillMode::ALL
            .into_iter()
            .find(|fill| fill.label().eq_ignore_ascii_case(text))
    }
}

/// One parsed edit of a clip's timing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ClipEdit {
    Duration(u32),
    Delay(u32),
    Easing(Ease),
    Direction(Direction),
    Iterations(f32),
    Fill(FillMode),
}

/// A clip's timing settings, as the Motion inspector's clip section shows them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipTiming {
    duration_ms: u32,
    delay_ms: u32,
    easing: Ease,
    direction: Direction,
    iterations: f32,
    fill: FillMode,
}

impl ClipTiming {
    /// The duration a new clip starts with.
    pub const DEFAULT_DURATION_MS: u32 = 300;
    /// Iterations that never stop.
    pub const INFINITE: f32 = f32::INFINITY;

    pub fn new() -> Self {
        Self {
            duration_ms: Self::DEFAULT_DURATION_MS,
            delay_ms: 0,
            easing: Ease::Linear,
            direction: Direction::Normal,
            iterations: 1.0,
            fill: FillMode::None,
        }
    }

    pub fn duration_ms(&self) -> u32 {
        self.duration_ms
    }

    pub fn delay_ms(&self) -> u32 {
        self.delay_ms
    }

    pub fn easing(&self) -> Ease {
        self.easing
    }

    pub fn direction(&self) -> Direction {
        self.direction
    }

    pub fn iterations(&self) -> f32 {
        self.iterations
    }

    pub fn fill(&self) -> FillMode {
        self.fill
    }

    /// What a row shows.
    pub fn text(&self, field: ClipField) -> String {
        match field {
            ClipField::Duration => format!("{}ms", self.duration_ms),
            ClipField::Delay => format!("{}ms", self.delay_ms),
            ClipField::Easing => self.easing.name().to_string(),
            ClipField::Direction => self.direction.label().to_string(),
            ClipField::Iterations if self.iterations == Self::INFINITE => "∞".to_string(),
            ClipField::Iterations => format!("{}", self.iterations),
            ClipField::Fill => self.fill.label().to_string(),
        }
    }

    /// Applies one edit; the other settings keep their values.
    pub fn apply(&mut self, edit: ClipEdit) {
        match edit {
            ClipEdit::Duration(ms) => self.duration_ms = ms,
            ClipEdit::Delay(ms) => self.delay_ms = ms,
            ClipEdit::Easing(ease) => self.easing = ease,
            ClipEdit::Direction(direction) => self.direction = direction,
            ClipEdit::Iterations(iterations) => self.iterations = iterations,
            ClipEdit::Fill(fill) => self.fill = fill,
        }
    }
}

impl Default for ClipTiming {
    fn default() -> Self {
        Self::new()
    }
}

/// The Motion inspector's model: the playhead it reads at and the clip timing it edits.
#[derive(Clone, Debug, PartialEq)]
pub struct Inspector {
    playback: Playback,
    timing: ClipTiming,
}

impl Inspector {
    pub fn new(duration_ms: u32) -> Self {
        Self {
            playback: Playback::new(duration_ms),
            timing: ClipTiming::new(),
        }
    }

    pub fn playback(&self) -> &Playback {
        &self.playback
    }

    pub fn playback_mut(&mut self) -> &mut Playback {
        &mut self.playback
    }

    pub fn timing(&self) -> &ClipTiming {
        &self.timing
    }

    pub fn seek(&mut self, t_ms: TimeMs) {
        self.playback.seek(t_ms);
    }

    /// The playhead in whole milliseconds: the time keyframes are stored at.
    pub fn key_time(&self) -> u32 {
        self.playback.time_ms().max(0.0) as u32
    }

    /// Reads one component field: its track's value at the playhead, else the layer's own value.
    ///
    /// `tracks` holds the property's component tracks, component `index` at `index`. A colour
    /// property has no number field, so only its keyed state is read.
    pub fn reading(
        &self,
        property: AnimProperty,
        index: usize,
        tracks: &[Track],
        base: Option<f32>,
    ) -> FieldReading {
        let track = tracks.get(index);
        let keyed = track.is_some_and(|t| t.key_at(self.key_time()).is_some());
        if property.is_color() {
            return FieldReading { value: None, keyed };
        }
        let value = track
            .and_then(|t| t.value_at(self.playback.time_ms()))
            .or(base)
            .map(|v| v as f64 * component_factor(property));
        FieldReading { value, keyed }
    }

    /// The diamond's state across the property's component tracks.
    pub fn key_state(&self, tracks: &[Track]) -> KeyState {
        key_state(tracks, self.key_time())
    }

    /// The command a field edit runs: one keyframe at the playhead with the typed value.
    pub fn field_edit(&self, property: AnimProperty, index: usize, shown: f64) -> InspectorCommand {
        InspectorCommand::SetKey {
            property,
            component: index,
            time_ms: self.key_time(),
            value: property.stored(index, shown) as f32,
        }
    }

    /// The command a diamond click runs: remove when every component is keyed, else add.
    pub fn diamond_edit(&self, property: AnimProperty, tracks: &[Track]) -> InspectorCommand {
        let time_ms = self.key_time();
        match self.key_state(tracks) {
            KeyState::Keyed => InspectorCommand::RemoveKey { property, time_ms },
            KeyState::Unkeyed | KeyState::Mixed => InspectorCommand::AddKey { property, time_ms },
        }
    }

    /// Parses and applies one clip-timing edit; `None` for unparseable text.
    pub fn edit_timing(&mut self, field: ClipField, text: &str) -> Option<ClipEdit> {
        let edit = parse_clip_field(field, text)?;
        self.timing.apply(edit);
        Some(edit)
    }
}

/// Parses a time field: `"300ms"`, `"0.3s"` or a bare number of milliseconds.
///
/// Negative, empty, non-finite and overflowing text is rejected.
pub fn parse_time_ms(text: &str) -> Option<u32> {
    let text = text.trim().to_ascii_lowercase();
    let (number, scale) = if let Some(number) = text.strip_suffix("ms") {
        (number.trim(), 1.0)
    } else if let Some(number) = text.strip_suffix('s') {
        (number.trim(), 1000.0)
    } else {
        (text.as_str(), 1.0)
    };
    let value: f64 = number.parse().ok()?;
    let ms = value * scale;
    if !ms.is_finite() || ms < 0.0 || ms > u32::MAX as f64 {
        return None;
    }
    Some(ms.round() as u32)
}

/// Parses an easing row: a preset's name, ignoring case.
fn parse_ease(text: &str) -> Option<Ease> {
    let text = text.trim();
    if text.eq_ignore_ascii_case(Ease::Linear.name()) {
        return Some(Ease::Linear);
    }
    Ease::PRESETS
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(text))
        .map(|(_, ease)| *ease)
}

/// Parses an iterations row: a positive count, or `infinite`.
fn parse_iterations(text: &str) -> Option<f32> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("infinite") || text == "∞" {
        return Some(ClipTiming::INFINITE);
    }
    let count: f32 = text.parse().ok()?;
    (count.is_finite() && count > 0.0).then_some(count)
}

/// Parses typed text into one clip-timing edit; `None` when it does not parse.
pub fn parse_clip_field(field: ClipField, text: &str) -> Option<ClipEdit> {
    match field {
        ClipField::Duration => parse_time_ms(text).map(ClipEdit::Duration),
        ClipField::Delay => parse_time_ms(text).map(ClipEdit::Delay),
        ClipField::Easing => parse_ease(text).map(ClipEdit::Easing),
        ClipField::Direction => Direction::parse(text).map(ClipEdit::Direction),
        ClipField::Iterations => parse_iterations(text).map(ClipEdit::Iterations),
        ClipField::Fill => FillMode::parse(text).map(ClipEdit::Fill),
    }
}

// ---------------------------------------------------------------------------
// The timeline drawing
// ---------------------------------------------------------------------------

/// Height of the time ruler above the lanes, in points.
pub const RULER_H: f32 = 24.0;

/// Height of one track lane, in points.
pub const ROW_H: f32 = 24.0;

/// Width of the row-label column left of the lanes, in points.
pub const LABEL_W: f32 = 140.0;

/// The smallest on-screen spacing between major ruler ticks, in points.
pub const MIN_TICK_PX: f32 = 56.0;

/// Half-width of a keyframe diamond, in points.
pub const KEY_R: f32 = 3.5;

/// One row of the timeline: a labelled track.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineRow {
    /// The label in the left column.
    pub label: SharedString,
    /// The track drawn in the lane.
    pub track: Track,
}

impl TimelineRow {
    /// A row labelled `label` for `track`.
    pub fn new(label: impl Into<SharedString>, track: Track) -> Self {
        Self {
            label: label.into(),
            track,
        }
    }
}

/// Everything the timeline draws: the rows, the transport, and the time scale.
#[derive(Clone, Debug, PartialEq)]
pub struct TimelineScene {
    /// One lane per row, top to bottom.
    pub rows: Vec<TimelineRow>,
    /// The playhead and the timeline's duration.
    pub playback: Playback,
    /// The time <-> x mapping of the lanes.
    pub axis: TimeAxis,
}

impl TimelineScene {
    /// A scene whose axis fits `width` points: time zero starts after the label column and the
    /// whole duration fits in the rest.
    pub fn fitted(rows: Vec<TimelineRow>, playback: Playback, width: f32) -> Self {
        let lane_width = (width - LABEL_W).max(1.0);
        Self {
            axis: TimeAxis::fitted(LABEL_W, lane_width, playback.duration_ms()),
            rows,
            playback,
        }
    }

    /// The height the rows need: the ruler plus one row per track.
    pub fn height(&self) -> f32 {
        RULER_H + self.rows.len() as f32 * ROW_H
    }
}

/// One tick of the time ruler.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tick {
    /// The time it marks, in milliseconds.
    pub time_ms: u32,
    /// Its x on the timeline, from [`TimeAxis::x_of`].
    pub x: f32,
    /// Whether it is a labelled major tick (a minor one is shorter and unlabelled).
    pub major: bool,
}

/// The smallest round step (1, 2 or 5 × 10ⁿ ms) whose ticks are at least [`MIN_TICK_PX`] apart on
/// `axis`.
pub fn tick_step(axis: &TimeAxis) -> u32 {
    let min_ms = MIN_TICK_PX / axis.pt_per_ms();
    let mut decade = 1u32;
    loop {
        for digit in [1, 2, 5] {
            let step = decade.saturating_mul(digit);
            if step as f32 >= min_ms {
                return step;
            }
        }
        if decade == u32::MAX {
            return u32::MAX;
        }
        decade = decade.saturating_mul(10);
    }
}

/// The ruler ticks between `left` and `right` points, up to `duration_ms`: a major tick every
/// [`tick_step`], with four minors between majors when the step divides.
pub fn ruler_ticks(axis: &TimeAxis, duration_ms: u32, left: f32, right: f32) -> Vec<Tick> {
    let step = tick_step(axis);
    let minor = if step.is_multiple_of(5) {
        (step / 5).max(1)
    } else if step.is_multiple_of(2) {
        (step / 2).max(1)
    } else {
        step.max(1)
    };
    // Start at the first minor at or before the left edge instead of walking from zero.
    let start = axis.time_of(left).max(0.0);
    let first = ((start / minor as f64).floor() as u64).saturating_mul(minor as u64);
    if first > duration_ms as u64 {
        return Vec::new();
    }
    let mut ticks = Vec::new();
    let mut t = first as u32;
    loop {
        let x = axis.x_of(t as f64);
        if x >= left && x <= right {
            ticks.push(Tick {
                time_ms: t,
                x,
                major: t.is_multiple_of(step),
            });
        }
        let Some(next) = t.checked_add(minor) else {
            break;
        };
        if next > duration_ms {
            break;
        }
        t = next;
    }
    ticks
}

/// The x of a keyframe's diamond: its time on the axis.
pub fn keyframe_x(axis: &TimeAxis, key: &Keyframe) -> f32 {
    axis.x_of(key.time_ms as f64)
}

/// The x of the playhead: the transport's time on the axis.
pub fn playhead_x(axis: &TimeAxis, playback: &Playback) -> f32 {
    axis.x_of(playback.time_ms())
}

/// The top y of lane `index`: lanes stack under the ruler, one row each.
pub fn lane_top(index: usize) -> f32 {
    RULER_H + index as f32 * ROW_H
}

/// The y of lane `index`'s centre line.
pub fn lane_center(index: usize) -> f32 {
    lane_top(index) + ROW_H / 2.0
}

/// The timeline as a plain GPUI element: the ruler, one lane per track, the keyframe diamonds at
/// [`TimeAxis::x_of`] of their times, the eased segment lines, the playhead at
/// [`Playback::time_ms`], and the row labels.
///
/// Read-only: it draws the scene it is given and handles no pointer input. Scrub and zoom
/// gestures are a later unit, which is why nothing here borrows the editor's live state.
pub struct TimelineView {
    scene: Rc<TimelineScene>,
}

impl TimelineView {
    /// The view of `scene`, shared with the caller so a redraw does not copy the tracks.
    pub fn new(scene: Rc<TimelineScene>) -> Self {
        Self { scene }
    }

    /// The view of a scene the caller does not need to keep.
    pub fn of(scene: TimelineScene) -> Self {
        Self::new(Rc::new(scene))
    }

    /// The scene this view draws.
    pub fn scene(&self) -> Rc<TimelineScene> {
        Rc::clone(&self.scene)
    }

    /// The element: the whole timeline, filling the bounds it is given.
    pub fn element(self) -> impl IntoElement {
        let scene = self.scene;
        div()
            .id("motion-timeline")
            .debug_selector(|| "motion-timeline".to_string())
            .size_full()
            .child(
                canvas(
                    move |bounds, _window, _app| bounds,
                    move |_bounds, bounds, window, app| {
                        paint_timeline(&scene, bounds, window, app);
                    },
                )
                .absolute()
                .size_full(),
            )
    }
}

/// The timeline's colours, read from the editor's theme.
struct TimelineInk {
    panel: Hsla,
    band: Hsla,
    border: Hsla,
    text: Hsla,
    muted: Hsla,
    accent: Hsla,
}

impl TimelineInk {
    fn of() -> Self {
        Self {
            panel: Hsla::from(rgb(theme::tokens_now().panel)),
            band: Hsla::from(rgb(theme::tokens_now().field)),
            border: Hsla::from(rgb(theme::tokens_now().border)),
            text: Hsla::from(rgb(theme::tokens_now().text)),
            muted: Hsla::from(rgb(theme::tokens_now().text_secondary)),
            accent: Hsla::from(rgb(theme::tokens_now().accent)),
        }
    }
}

/// Draws the timeline's primitives into the window.
struct TimelinePainter<'a> {
    window: &'a mut Window,
    app: &'a mut App,
}

impl TimelinePainter<'_> {
    /// A filled rounded rectangle.
    fn fill(&mut self, bounds: Bounds<Pixels>, radius: f32, colour: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: Corners::all(px(radius)),
            background: colour.into(),
            border_widths: Default::default(),
            border_color: colour.alpha(0.0),
            border_style: Default::default(),
        });
    }

    /// A rectangular outline `width` thick.
    fn outline(&mut self, bounds: Bounds<Pixels>, width: f32, colour: Hsla) {
        if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            return;
        }
        self.window.paint_quad(PaintQuad {
            bounds,
            corner_radii: Corners::all(px(0.0)),
            background: colour.alpha(0.0).into(),
            border_widths: Edges::all(px(width)),
            border_color: colour,
            border_style: Default::default(),
        });
    }

    /// A line through two window points.
    fn line(&mut self, a: GPoint<f32>, b: GPoint<f32>, width: f32, colour: Hsla) {
        let mut path = PathBuilder::stroke(px(width));
        path.move_to(px_point(a));
        path.line_to(px_point(b));
        if let Ok(path) = path.build() {
            self.window.paint_path(path, colour);
        }
    }

    /// A filled diamond centred at `c`.
    fn diamond(&mut self, c: GPoint<f32>, r: f32, colour: Hsla) {
        let mut path = PathBuilder::fill();
        path.move_to(px_point(point(c.x, c.y - r)));
        path.line_to(px_point(point(c.x + r, c.y)));
        path.line_to(px_point(point(c.x, c.y + r)));
        path.line_to(px_point(point(c.x - r, c.y)));
        path.close();
        if let Ok(path) = path.build() {
            self.window.paint_path(path, colour);
        }
    }

    /// A filled triangle: the playhead's head.
    fn triangle(&mut self, a: GPoint<f32>, b: GPoint<f32>, c: GPoint<f32>, colour: Hsla) {
        let mut path = PathBuilder::fill();
        path.move_to(px_point(a));
        path.line_to(px_point(b));
        path.line_to(px_point(c));
        path.close();
        if let Ok(path) = path.build() {
            self.window.paint_path(path, colour);
        }
    }

    /// Text with its top-left at `at`.
    fn text(&mut self, text: &str, at: GPoint<f32>, size: f32, colour: Hsla) {
        let run = TextRun {
            len: text.len(),
            font: self.window.text_style().font(),
            color: colour,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let line = self.window.text_system().shape_line(
            SharedString::from(text.to_owned()),
            px(size),
            &[run],
            None,
        );
        let _ = line.paint(
            point(px(at.x), px(at.y)),
            px(size * 1.2),
            TextAlign::Left,
            None,
            self.window,
            self.app,
        );
    }

    /// A small rounded badge at `centre` holding `curve`, an easing's sampled `[t, value]` points.
    fn curve_badge(&mut self, centre: GPoint<f32>, curve: &[[f32; 2]], ink: &TimelineInk) {
        let r = 8.0;
        let bounds = Bounds::new(
            point(px(centre.x - r), px(centre.y - r)),
            size(px(r * 2.0), px(r * 2.0)),
        );
        self.fill(bounds, 3.0, ink.panel);
        self.outline(bounds, 1.0, ink.accent.alpha(0.8));
        let (inner, lo, hi) = (r - 2.0, centre.y - r + 2.0, centre.y + r - 2.0);
        let mut path = PathBuilder::stroke(px(1.0));
        for (i, [t, v]) in curve.iter().enumerate() {
            let x = centre.x - inner + t * inner * 2.0;
            let y = (centre.y + inner - v * inner * 2.0).clamp(lo, hi);
            if i == 0 {
                path.move_to(px_point(point(x, y)));
            } else {
                path.line_to(px_point(point(x, y)));
            }
        }
        if let Ok(path) = path.build() {
            self.window.paint_path(path, ink.text);
        }
    }
}

/// A point in points as one in pixels.
fn px_point(p: GPoint<f32>) -> GPoint<Pixels> {
    point(px(p.x), px(p.y))
}

/// A ruler tick's label: seconds with two decimals.
fn tick_label(time_ms: u32) -> String {
    format!("{:.2}s", time_ms as f64 / 1000.0)
}

/// Draw the timeline: the ruler, the lanes with their labels, the segments, the keyframes, and
/// the playhead.
fn paint_timeline(
    scene: &TimelineScene,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    app: &mut App,
) {
    let ink = TimelineInk::of();
    let mut p = TimelinePainter { window, app };
    let (left, top) = (f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    let (right, bottom) = (
        left + f32::from(bounds.size.width),
        top + f32::from(bounds.size.height),
    );
    p.fill(bounds, 0.0, ink.panel);
    // The label column and its divider.
    let labels = Bounds::new(
        bounds.origin,
        size(px(LABEL_W.min(right - left)), bounds.size.height),
    );
    p.fill(labels, 0.0, ink.band);
    let lane_left = (left + LABEL_W).min(right);
    p.line(
        point(lane_left, top),
        point(lane_left, bottom),
        1.0,
        ink.border,
    );
    // The ruler band and its bottom edge.
    let ruler = Bounds::new(
        point(px(lane_left), px(top)),
        size(
            px((right - lane_left).max(0.0)),
            px(RULER_H.min(bottom - top)),
        ),
    );
    p.fill(ruler, 0.0, ink.band);
    p.line(
        point(left, top + RULER_H),
        point(right, top + RULER_H),
        1.0,
        ink.border,
    );
    for tick in ruler_ticks(&scene.axis, scene.playback.duration_ms(), lane_left, right) {
        let h = if tick.major { 7.0 } else { 3.0 };
        let colour = if tick.major { ink.muted } else { ink.border };
        p.line(
            point(tick.x, top + RULER_H - h),
            point(tick.x, top + RULER_H),
            1.0,
            colour,
        );
        if tick.major {
            p.text(
                &tick_label(tick.time_ms),
                point(tick.x + 3.0, top + 2.0),
                9.0,
                ink.muted,
            );
        }
    }
    // One lane per row: its label, its baseline, its eased segments, and its keyframes.
    for (i, row) in scene.rows.iter().enumerate() {
        let y = top + lane_top(i);
        if y > bottom {
            break;
        }
        let cy = y + ROW_H / 2.0;
        p.line(
            point(left, y + ROW_H),
            point(right, y + ROW_H),
            1.0,
            ink.border.alpha(0.5),
        );
        p.text(
            row.label.as_str(),
            point(left + 10.0, cy - 6.0),
            10.5,
            ink.text,
        );
        p.line(point(lane_left, cy), point(right, cy), 1.0, ink.border);
        for segment in row.track.segments() {
            let xa = keyframe_x(&scene.axis, segment.start);
            let xb = keyframe_x(&scene.axis, segment.end);
            if xb < lane_left || xa > right {
                continue;
            }
            let (xa, xb) = (xa.max(lane_left), xb.min(right));
            let off = KEY_R.min((xb - xa) / 2.0);
            p.line(
                point(xa + off, cy),
                point(xb - off, cy),
                1.0,
                ink.accent.alpha(0.45),
            );
            if xb - xa >= 24.0 {
                p.curve_badge(
                    point((xa + xb) / 2.0, cy),
                    &segment.easing().sample(16),
                    &ink,
                );
            }
        }
        for key in row.track.keys() {
            let x = keyframe_x(&scene.axis, key);
            if x < lane_left || x > right {
                continue;
            }
            p.diamond(point(x, cy), KEY_R, ink.accent);
        }
    }
    // The playhead over everything, from the ruler's tick line to the bottom.
    let x = playhead_x(&scene.axis, &scene.playback);
    if x >= lane_left && x <= right {
        let head = top + RULER_H;
        p.line(point(x, head - 6.0), point(x, bottom), 1.0, ink.accent);
        p.triangle(
            point(x - 4.0, head - 8.0),
            point(x + 4.0, head - 8.0),
            point(x, head - 1.0),
            ink.accent,
        );
    }
}

/// One sound an animation carries: a sound file played over a span of the timeline.
///
/// This is the model only: nothing is decoded or played. The reference decodes each file into
/// samples and mixes its tracks under the preview's clock; here an event says what would sound,
/// when, and how loudly, and [`SoundTrack`] schedules a set of events against the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundEvent {
    /// The sound file's source key, as the document keeps it.
    pub source: String,
    /// Timeline time (ms) the event starts at.
    pub start_ms: u32,
    /// Where in the file the event starts playing.
    pub trim_in_ms: u32,
    /// Where in the file the event stops playing.
    pub trim_out_ms: u32,
    /// Playback level, `0..=1`.
    pub volume: f32,
    /// Whether the event sounds; a disabled event keeps its place and its markers.
    pub enabled: bool,
}

impl SoundEvent {
    /// The whole of a `duration_ms` file, from `start_ms` on the timeline.
    pub fn new(source: impl Into<String>, start_ms: u32, duration_ms: u32) -> Self {
        Self {
            source: source.into(),
            start_ms,
            trim_in_ms: 0,
            trim_out_ms: duration_ms,
            volume: 1.0,
            enabled: true,
        }
    }

    /// An event covering a keyframe segment: the span between two keys.
    pub fn over_segment(segment: &Segment<'_>, source: impl Into<String>) -> Self {
        let (start, end) = segment.range_ms();
        Self::new(source, start, end.saturating_sub(start))
    }

    pub fn with_volume(mut self, volume: f32) -> Self {
        self.set_volume(volume);
        self
    }

    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Sets the level, kept within `0..=1` (0 when it is not a number).
    pub fn set_volume(&mut self, volume: f32) {
        self.volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }

    /// How long the file excerpt the event plays is.
    pub fn duration_ms(&self) -> u32 {
        self.trim_out_ms.saturating_sub(self.trim_in_ms)
    }

    /// The event's span on the timeline, `(start, end)`.
    pub fn span_ms(&self) -> (u32, u32) {
        (
            self.start_ms,
            self.start_ms.saturating_add(self.duration_ms()),
        )
    }

    /// Whether the event covers `t_ms`: its start included, its end not.
    pub fn is_active_at(&self, t_ms: TimeMs) -> bool {
        let (start, end) = self.span_ms();
        t_ms >= start as f64 && t_ms < end as f64
    }

    /// Where in the file `t_ms` of the timeline falls, while the event covers it.
    pub fn source_ms(&self, t_ms: TimeMs) -> Option<f64> {
        if !self.is_active_at(t_ms) {
            return None;
        }
        Some(self.trim_in_ms as f64 + (t_ms - self.start_ms as f64))
    }

    /// The level heard at `t_ms`: the volume while the event is enabled and covers it, else 0.
    pub fn gain_at(&self, t_ms: TimeMs) -> f32 {
        if self.enabled && self.is_active_at(t_ms) {
            self.volume
        } else {
            0.0
        }
    }

    /// The markers this event puts on the timeline: where it starts and where it ends.
    pub fn markers(&self) -> [SoundMarker; 2] {
        let (start, end) = self.span_ms();
        [
            SoundMarker {
                time_ms: start,
                kind: SoundMarkerKind::Start,
            },
            SoundMarker {
                time_ms: end,
                kind: SoundMarkerKind::End,
            },
        ]
    }
}

/// Which end of a sound a marker marks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SoundMarkerKind {
    /// A sound starts here.
    Start,
    /// A sound ends here.
    End,
}

/// A point on the timeline where a sound starts or ends, for drawing and snapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SoundMarker {
    pub time_ms: u32,
    pub kind: SoundMarkerKind,
}

/// The sounds an animation carries, in timeline order.
///
/// Scheduling only: which events cover a time, where in their files that is, and the level they
/// add up to. Nothing here decodes or plays audio.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SoundTrack {
    events: Vec<SoundEvent>,
}

impl SoundTrack {
    pub fn new() -> Self {
        Self::default()
    }

    /// A track of `events`, in timeline order.
    pub fn from_events(events: impl IntoIterator<Item = SoundEvent>) -> Self {
        let mut track = Self {
            events: events.into_iter().collect(),
        };
        track.normalize();
        track
    }

    /// Sorts by start time, drops events that play nothing, and keeps levels within full scale.
    pub fn normalize(&mut self) {
        self.events.retain(|event| event.duration_ms() > 0);
        self.events
            .sort_by_key(|event| (event.start_ms, event.trim_in_ms));
        for event in &mut self.events {
            let volume = event.volume;
            event.set_volume(volume);
        }
    }

    pub fn events(&self) -> &[SoundEvent] {
        &self.events
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Adds `event`, keeping the track in timeline order.
    pub fn add(&mut self, event: SoundEvent) {
        self.events.push(event);
        self.normalize();
    }

    pub fn remove(&mut self, index: usize) -> Option<SoundEvent> {
        if index < self.events.len() {
            Some(self.events.remove(index))
        } else {
            None
        }
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }

    /// Silences or sounds the event at `index`; its place and markers stay.
    pub fn set_enabled(&mut self, index: usize, enabled: bool) {
        if let Some(event) = self.events.get_mut(index) {
            event.enabled = enabled;
        }
    }

    /// Sets the level of the event at `index`, kept within `0..=1`.
    pub fn set_volume(&mut self, index: usize, volume: f32) {
        if let Some(event) = self.events.get_mut(index) {
            event.set_volume(volume);
        }
    }

    /// The end of the last sound: content length, 0 when empty.
    pub fn duration_ms(&self) -> u32 {
        self.events
            .iter()
            .map(|event| event.span_ms().1)
            .max()
            .unwrap_or(0)
    }

    /// What sounds at `t_ms`, and where in each file: the enabled events covering it.
    pub fn active_at(&self, t_ms: TimeMs) -> impl Iterator<Item = (&SoundEvent, f64)> {
        self.events.iter().filter_map(move |event| {
            let at = event.source_ms(t_ms)?;
            event.enabled.then_some((event, at))
        })
    }

    /// What sounds at the playhead.
    pub fn active_at_playhead(
        &self,
        playback: &Playback,
    ) -> impl Iterator<Item = (&SoundEvent, f64)> {
        self.active_at(playback.time_ms())
    }

    /// The level of everything sounding at `t_ms`, added up and kept within full scale.
    pub fn level_at(&self, t_ms: TimeMs) -> f32 {
        self.active_at(t_ms)
            .map(|(event, _)| event.volume)
            .sum::<f32>()
            .clamp(0.0, 1.0)
    }

    /// Every sound's start and end, in timeline order: one marker per point and kind, a start
    /// before an end at the same time.
    pub fn markers(&self) -> Vec<SoundMarker> {
        let mut markers: Vec<SoundMarker> =
            self.events.iter().flat_map(SoundEvent::markers).collect();
        markers.sort();
        markers.dedup();
        markers
    }
}

#[cfg(test)]
mod tests {
    use super::{
        content_duration_ms, spring_angular_frequency, spring_at, spring_damping_ratio,
        spring_overshoot, spring_settle_secs, spring_stiffness_damping, styles, summary, Ease,
        Keyframe, LoopMode, MotionCommand, Pick, Playback, SpringAlgorithm, StyleMenu, TimeAxis,
        Track, SPRING_SETTLE_EPS,
    };

    #[test]
    fn every_curve_stays_finite_and_lands_on_its_ends() {
        let mut curves: Vec<Ease> = Ease::PRESETS.iter().map(|(_, e)| *e).collect();
        // Steep and crossing control points push the solver off its fast path.
        curves.extend([
            Ease::bezier(1.0, 0.0, 0.0, 1.0),
            Ease::bezier(0.0, 1.5, 1.0, -0.5),
            Ease::bezier(1.0, 1.0, 1.0, 0.0),
        ]);
        curves.push(Ease::spring_with(0.6, SpringAlgorithm::default(), 1.0));
        for e in curves {
            for i in 0..=20 {
                assert!(e.ease(i as f32 / 20.0).is_finite(), "{e:?}");
            }
            assert!((e.ease(1.0) - 1.0).abs() < 1e-3, "{e:?} ends at 1");
            assert!(e.ease(f32::NAN).is_finite(), "{e:?}");
        }
    }

    #[test]
    fn heavily_damped_springs_settle_without_overshoot() {
        // Critically damped (c = 2 * sqrt(k * m)) and overdamped.
        for damping in [20.0, 60.0] {
            let mut last = 0.0;
            for i in 1..=40 {
                let v = spring_at(1.0, 100.0, damping, i as f32 * 0.05);
                assert!(
                    v >= last - 1e-5 && v <= 1.0 + 1e-5,
                    "damping {damping}: {v} after {last}"
                );
                last = v;
            }
            assert!(last > 0.9, "damping {damping} comes to rest near 1: {last}");
            let settle = spring_settle_secs(1.0, 100.0, damping);
            assert!(settle > 0.0 && settle <= 4.0);
        }
        assert!(
            spring_settle_secs(1.0, 100.0, 60.0) > spring_settle_secs(1.0, 100.0, 20.0),
            "overdamped is slower"
        );
    }

    #[test]
    fn custom_curves_name_convert_and_sanitize() {
        assert_ne!(Ease::bezier(0.2, 0.1, 0.3, 1.0).name(), Ease::Linear.name());
        assert_eq!(
            Ease::SpringBouncy.to_custom().elasticity(),
            Ease::SpringBouncy.elasticity()
        );
        assert_eq!(
            Ease::EaseIn.to_custom().control_points(),
            Ease::EaseIn.control_points()
        );
        assert_eq!(Ease::Hold.to_custom(), Ease::Hold);
        let spring = Ease::CustomSpring {
            elasticity: f32::NAN,
            algorithm: SpringAlgorithm::default(),
            mass: -1.0,
        }
        .sanitized();
        assert!(
            spring.elasticity().is_some_and(f32::is_finite)
                && spring.mass().is_some_and(|m| m > 0.0)
        );
        let bezier = Ease::CustomBezier([f32::NAN, f32::INFINITY, 0.5, 1.0]).sanitized();
        assert!(bezier
            .control_points()
            .is_some_and(|c| c.iter().all(|v| v.is_finite())));
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    fn all_curves() -> Vec<Ease> {
        let mut v: Vec<Ease> = Ease::PRESETS.iter().map(|p| p.1).collect();
        v.extend([
            Ease::bezier(0.07, 0.97, 0.58, 1.0),
            Ease::spring(0.0),
            Ease::spring(0.25),
            Ease::spring(1.0),
            Ease::spring(1.2),
        ]);
        v
    }

    #[test]
    fn endpoints_are_exact() {
        for e in all_curves() {
            assert_eq!(e.ease(0.0), 0.0, "{e:?} start");
            assert_eq!(e.ease(1.0), 1.0, "{e:?} end");
            assert_eq!(e.ease(-3.0), 0.0);
            assert_eq!(e.ease(7.0), 1.0);
            assert_eq!(e.ease(f32::NAN), 0.0);
        }
    }

    #[test]
    fn hold_steps() {
        assert_eq!(Ease::Hold.ease(0.5), 0.0);
        assert_eq!(Ease::Hold.ease(1.0), 1.0);
        let pts = Ease::Hold.sample(4);
        assert!(pts.contains(&[1.0, 0.0]) && pts.last() == Some(&[1.0, 1.0]));
    }

    #[test]
    fn standard_curves_have_expected_shape() {
        assert!(Ease::EaseIn.ease(0.5) < 0.5);
        assert!(Ease::EaseOut.ease(0.5) > 0.5);
        assert!(close(Ease::EaseInOut.ease(0.5), 0.5));
        assert!(close(Ease::Linear.ease(0.3), 0.3));
        assert!((Ease::EaseInOut.ease(0.25) - 0.129).abs() < 0.01);
    }

    #[test]
    fn standard_curves_are_monotonic() {
        // The plain CSS set (no back overshoot, no spring) never moves backwards.
        for e in [
            Ease::Hold,
            Ease::Linear,
            Ease::EaseIn,
            Ease::EaseOut,
            Ease::EaseInOut,
        ] {
            let mut last = 0.0;
            for i in 0..=100 {
                let v = e.ease(i as f32 / 100.0);
                assert!(v >= last - 1e-5, "{e:?} falls at t = {}", i as f32 / 100.0);
                last = v;
            }
        }
    }

    #[test]
    fn spring_mapping() {
        // ζ = clamp(1 − e, .03, .9999); ω₀ = (K + ln(1 + ζ/√(1−ζ²)))/ζ; k = ω₀², c = 2ζω₀.
        assert!(close(spring_damping_ratio(0.6), 0.4));
        assert!((spring_angular_frequency(0.6, SpringAlgorithm::Envelope) - 18.175).abs() < 0.01);
        let (k, c) = spring_stiffness_damping(0.6, 1.0, SpringAlgorithm::Envelope);
        assert!((k - 330.3).abs() < 0.5, "{k}");
        assert!((c - 14.54).abs() < 0.02, "{c}");
        // The mass only rescales the physical pair; ζ and ω₀ (and so the curve) stay put.
        let (k2, c2) = spring_stiffness_damping(0.6, 2.0, SpringAlgorithm::Envelope);
        assert!((k2 - 2.0 * k).abs() < 0.5 && (c2 - 2.0 * c).abs() < 0.05);
        assert!((spring_overshoot(0.6) - 0.2538).abs() < 0.001);
        // The mapping clamps at both ends; a higher elasticity is both faster and bouncier.
        assert!(close(spring_damping_ratio(-2.0), 0.9999));
        assert!(close(spring_damping_ratio(5.0), 0.03));
        let env = SpringAlgorithm::Envelope;
        assert!(spring_angular_frequency(1.0, env) > spring_angular_frequency(0.2, env));
        assert!(spring_overshoot(1.0) > spring_overshoot(0.2));
        // The segment is the settle duration: the curve peaks at 1 + overshoot and ends on 1.
        for e in [0.0, 0.2, 0.5, 0.6, 0.8, 1.0] {
            let unit = Ease::spring(e);
            assert_eq!(unit.ease(1.0), 1.0);
            let peak = (1..=1000)
                .map(|i| unit.ease(i as f32 / 1000.0))
                .fold(0.0f32, f32::max);
            assert!(
                (peak - (1.0 + spring_overshoot(e))).abs() < 0.01,
                "{e}: {peak}"
            );
        }
    }

    #[test]
    fn tight_envelope_is_the_exact_one() {
        // Loose bound `1 + B` and auxiliary-angle amplitude `1/√(1−ζ²)` both hit the settle
        // epsilon at t = 1, but the tight one is the peak the curve can actually reach, so it
        // recovers a lower — exact — frequency and uses the whole segment.
        for e in [0.0, 0.25, 0.6, 0.9] {
            let z = spring_damping_ratio(e);
            let root = (1.0 - z * z).sqrt();
            let a = spring_angular_frequency(e, SpringAlgorithm::Envelope);
            let b = spring_angular_frequency(e, SpringAlgorithm::Tight);
            assert!(b < a, "{e}: tight {b} should be below loose {a}");
            assert!(
                ((-z * a).exp() * (1.0 + z / root) - SPRING_SETTLE_EPS).abs() < 2e-4,
                "{e} loose"
            );
            assert!(
                ((-z * b).exp() / root - SPRING_SETTLE_EPS).abs() < 2e-4,
                "{e} tight"
            );
        }
        // e = 0.6 → ζ = 0.4: (K − ½ln 0.84)/0.4 = 17.487.
        assert!((spring_angular_frequency(0.6, SpringAlgorithm::Tight) - 17.487).abs() < 0.01);
        // The tight curve runs at the lower, exact frequency, so at the same instant it has
        // travelled a little less than the loose one.
        let (loose, exact) = (
            Ease::spring(0.6),
            Ease::spring_with(0.6, SpringAlgorithm::Tight, 1.0),
        );
        assert!(exact.ease(0.4) < loose.ease(0.4));
        assert_eq!(exact.ease(0.0), 0.0);
        assert_eq!(exact.ease(1.0), 1.0);
    }

    #[test]
    fn presets_and_names() {
        assert_eq!(Ease::EaseOut.name(), "Ease out");
        assert_eq!(Ease::bezier(0.1, 0.2, 0.3, 0.4).name(), "Custom bezier");
        assert_eq!(Ease::spring(0.4).name(), "Custom spring");
        assert_eq!(Ease::SpringQuick.name(), "Quick");
        assert_eq!(Ease::default(), Ease::Linear);
    }

    #[test]
    fn every_preset_names_itself() {
        for (label, e) in Ease::PRESETS {
            assert_eq!(e.name(), label, "{e:?}");
        }
    }

    /// Two keys, 0 -> 0 and 100 -> 10, the first eased by `easing`.
    fn eased_track(easing: Ease) -> Track {
        Track::from_keys([
            Keyframe::new(0, 0.0).with_easing(easing),
            Keyframe::new(100, 10.0),
        ])
    }

    #[test]
    fn segment_lookup_at_boundaries() {
        let track = Track::from_keys([
            Keyframe::new(0, 0.0),
            Keyframe::new(100, 10.0),
            Keyframe::new(300, 4.0),
        ]);
        assert_eq!(track.segment_start(-1.0), None);
        assert_eq!(track.segment_start(0.0), Some(0));
        assert_eq!(track.segment_start(99.9), Some(0));
        assert_eq!(track.segment_start(100.0), Some(1));
        assert_eq!(track.segment_start(299.9), Some(1));
        assert_eq!(track.segment_start(300.0), Some(2));
        assert_eq!(track.segment_start(1e9), Some(2));
        // The last keyframe starts no segment.
        assert_eq!(track.segment(2), None);
        assert_eq!(track.segment_at(300.0), None);
        assert_eq!(
            track.segment_at(150.0).map(|s| s.range_ms()),
            Some((100, 300))
        );
        // At a keyframe's exact time the value is that keyframe's, whatever the easing.
        for t in [0.0, 100.0, 300.0] {
            assert_eq!(track.value_at(t), track.key_at(t as u32).map(|k| k.value));
        }
    }

    #[test]
    fn interpolation_between_keyframes_with_each_easing() {
        let easings = [
            Ease::Hold,
            Ease::Linear,
            Ease::EaseIn,
            Ease::EaseOut,
            Ease::EaseInOut,
            Ease::EaseInBack,
            Ease::EaseOutBack,
            Ease::SpringBouncy,
            Ease::bezier(0.2, 0.9, 0.4, 1.0),
            Ease::spring(0.6),
        ];
        for easing in easings {
            let track = eased_track(easing);
            let segment = track.segment(0).expect("two keys make one segment");
            for t in [0.0, 25.0, 50.0, 75.0, 100.0] {
                let expected = 10.0 * easing.ease((t / 100.0) as f32);
                let value = track.value_at(t).expect("two keys always have a value");
                assert!(
                    (value - expected).abs() < 1e-5,
                    "{easing:?} at {t}: {value} vs {expected}"
                );
                assert!(
                    (segment.value_at(t) - expected).abs() < 1e-5,
                    "{easing:?} segment at {t}"
                );
            }
            // Clamped outside the keys: the first value before, the last after.
            assert_eq!(track.value_at(-50.0), Some(0.0));
            assert_eq!(track.value_at(500.0), Some(10.0));
        }
        // Hold keeps the start value until the next key, then jumps.
        let hold = eased_track(Ease::Hold);
        assert_eq!(hold.value_at(99.9), Some(0.0));
        assert_eq!(hold.value_at(100.0), Some(10.0));
        // Linear is exactly the fraction of the way across.
        assert_eq!(eased_track(Ease::Linear).value_at(25.0), Some(2.5));
    }

    #[test]
    fn loop_wrap() {
        let mut playback = Playback::new(1000);
        playback.set_loop_mode(LoopMode::Loop);
        playback.play();
        playback.seek(900.0);
        assert!(playback.advance(200.0));
        assert!((playback.time_ms() - 100.0).abs() < 1e-9);
        // Landing exactly on the end wraps to the start.
        playback.seek(900.0);
        playback.advance(100.0);
        assert_eq!(playback.time_ms(), 0.0);
        // Several laps wrap by the remainder.
        playback.seek(100.0);
        playback.advance(2500.0);
        assert!((playback.time_ms() - 600.0).abs() < 1e-9);
        // Once: stops at the end and pauses.
        playback.set_loop_mode(LoopMode::Once);
        playback.seek(900.0);
        playback.play();
        playback.advance(200.0);
        assert_eq!(playback.time_ms(), 1000.0);
        assert!(!playback.is_playing());
        // Paused, or no time passing, never moves.
        assert!(!playback.advance(100.0));
        playback.play();
        assert!(!playback.advance(0.0));
        // The playhead stays inside the timeline.
        playback.seek(5000.0);
        assert_eq!(playback.time_ms(), 1000.0);
        playback.set_duration(400);
        assert_eq!(playback.time_ms(), 400.0);
    }

    #[test]
    fn duration_comes_from_the_last_keyframe() {
        let mut track = Track::from_keys([Keyframe::new(0, 0.0), Keyframe::new(250, 1.0)]);
        assert_eq!(track.duration_ms(), 250);
        track.set_key(Keyframe::new(800, 2.0));
        assert_eq!(track.duration_ms(), 800);
        track.set_key(Keyframe::new(900, 3.0));
        track.remove_key(900);
        assert_eq!(track.duration_ms(), 800);
        assert_eq!(Track::new().duration_ms(), 0);
        let other = Track::from_keys([Keyframe::new(1200, 0.0)]);
        assert_eq!(content_duration_ms(&[track, other]), 1200);
        assert_eq!(content_duration_ms(&[]), 0);
        // Keys arriving out of order and twice on one time still give one sorted track.
        let messy = Track::from_keys([
            Keyframe::new(100, 5.0),
            Keyframe::new(0, 1.0),
            Keyframe::new(100, 7.0),
        ]);
        assert_eq!(messy.len(), 2);
        assert_eq!(
            messy.keys().iter().map(|k| k.time_ms).collect::<Vec<_>>(),
            vec![0, 100]
        );
        assert_eq!(messy.key_at(100).map(|k| k.value), Some(7.0));
    }

    #[test]
    fn time_x_round_trip_at_two_zooms() {
        let base = TimeAxis::fitted(10.0, 600.0, 2000);
        for zoom in [1.0, 4.0] {
            let axis = base.with_zoom(zoom);
            for t in [0.0, 250.0, 1000.0, 2000.0] {
                let back = axis.time_of(axis.x_of(t));
                assert!((back - t).abs() < 0.01, "zoom {zoom}, t {t}: {back}");
            }
            for x in [10.0, 250.0, 610.0] {
                let back = axis.x_of(axis.time_of(x));
                assert!((back - x).abs() < 0.01, "zoom {zoom}, x {x}: {back}");
            }
        }
        // Zooming scales the distance from the origin.
        let one = base.x_of(1000.0) - base.x_of(0.0);
        let zoomed = base.with_zoom(4.0);
        let four = zoomed.x_of(1000.0) - zoomed.x_of(0.0);
        assert!((four - 4.0 * one).abs() < 0.01);
        // Zooming around an anchor keeps the time under it on screen.
        let mut axis = base;
        let t = axis.time_of(250.0);
        axis.zoom_around(8.0, 250.0);
        assert!((axis.time_of(250.0) - t).abs() < 0.01);
        assert!((axis.x_of(t) - 250.0).abs() < 0.01);
        // The visible range inverts its edges.
        let (lo, hi) = axis.visible_range(0.0, 500.0);
        assert!(lo < hi);
        assert!((axis.x_of(lo) - 0.0).abs() < 0.01 && (axis.x_of(hi) - 500.0).abs() < 0.01);
    }

    /// The menu lists every preset in dropdown order, checks the one the selection uses, and
    /// shows the selection's name; a custom curve is named but matches no preset.
    #[test]
    fn style_menu_lists_every_preset_and_marks_the_selections() {
        let menu = styles(Some(Ease::EaseOut));
        let names: Vec<&str> = menu.entries().iter().map(|e| e.name).collect();
        let presets: Vec<&str> = Ease::PRESETS.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, presets);
        assert_eq!((menu.current(), menu.linked()), (Some(3), Some("Ease out")));
        assert!((0..menu.entries().len()).all(|i| menu.is_checked(i) == (i == 3)));
        assert!(menu.can_detach());
        assert_eq!(summary(Ease::EaseOut), "Ease out · curve");

        // A custom curve is not a preset: nothing is checked, but its name still shows.
        let menu = styles(Some(Ease::bezier(0.2, 0.0, 0.2, 1.0)));
        assert_eq!(
            (menu.current(), menu.linked()),
            (None, Some("Custom bezier"))
        );
        assert!((0..menu.entries().len()).all(|i| !menu.is_checked(i)));
        assert_eq!(summary(Ease::SpringBouncy), "Bouncy · spring");

        // No selection: the presets are still offered, and nothing is checked or linked.
        let menu = styles(None);
        assert_eq!(menu.entries().len(), Ease::PRESETS.len());
        assert_eq!((menu.current(), menu.linked()), (None, None));
        assert!(!menu.can_detach());
    }

    /// Every row runs its own command; Detach runs only with a selection, and nothing runs past
    /// the end of the list.
    #[test]
    fn each_style_runs_its_own_command() {
        let menu = styles(Some(Ease::Linear));
        let commands: Vec<MotionCommand> = (0..menu.entries().len())
            .map(|i| {
                menu.command(Pick::Apply(i))
                    .expect("every row runs a command")
            })
            .collect();
        for (i, command) in commands.iter().enumerate() {
            assert_eq!(*command, MotionCommand::SetEase(menu.entries()[i].ease));
        }
        for i in 0..commands.len() {
            for j in (i + 1)..commands.len() {
                assert_ne!(
                    commands[i], commands[j],
                    "entries {i} and {j} share a command"
                );
            }
        }
        assert_eq!(
            menu.command(Pick::Apply(menu.entries().len())),
            None,
            "no command past the end"
        );
        assert_eq!(menu.command(Pick::Detach), Some(MotionCommand::Detach));
        assert_eq!(styles(None).command(Pick::Detach), None);
    }

    /// The menu toggles open and closed, and a pick that runs a command shuts it.
    #[test]
    fn the_style_menu_opens_closes_and_shuts_on_a_pick() {
        let menu = styles(Some(Ease::SpringBouncy));
        let mut state = StyleMenu::new();
        assert!(!state.is_open());
        state.toggle();
        assert!(state.is_open());
        state.close();
        assert!(!state.is_open());
        state.open();
        assert!(state.is_open());

        assert_eq!(
            state.pick(&menu, Pick::Apply(1)),
            Some(MotionCommand::SetEase(Ease::Linear))
        );
        assert!(!state.is_open());

        // A pick with nothing to run leaves the menu as it was.
        state.open();
        assert_eq!(state.pick(&menu, Pick::Apply(99)), None);
        assert!(state.is_open());
    }
}

#[cfg(test)]
mod inspector_tests {
    use super::{
        parse_clip_field, parse_time_ms, AnimProperty, ClipEdit, ClipField, ClipTiming, Direction,
        Ease, FillMode, Inspector, InspectorCommand, KeyState, Keyframe, Section, Track,
    };

    fn track(keys: &[(u32, f32)]) -> Track {
        Track::from_keys(keys.iter().map(|&(time, value)| Keyframe::new(time, value)))
    }

    fn close(a: Option<f64>, b: f64) -> bool {
        a.is_some_and(|a| (a - b).abs() < 1e-4)
    }

    #[test]
    fn a_field_reads_its_track_at_the_playhead() {
        let mut inspector = Inspector::new(1000);
        inspector.seek(50.0);
        let tracks = [
            track(&[(0, 0.0), (100, 10.0)]),
            track(&[(0, 4.0), (100, 8.0)]),
        ];
        let x = inspector.reading(AnimProperty::Position, 0, &tracks, None);
        assert!(close(x.value(), 5.0));
        let y = inspector.reading(AnimProperty::Position, 1, &tracks, None);
        assert!(close(y.value(), 6.0));
        assert!(!x.is_keyed());
    }

    #[test]
    fn a_field_falls_back_to_the_layer_and_is_mixed_without_one() {
        let inspector = Inspector::new(1000);
        let empty = [track(&[])];
        assert_eq!(
            inspector
                .reading(AnimProperty::Width, 0, &empty, Some(120.0))
                .value(),
            Some(120.0)
        );
        let mixed = inspector.reading(AnimProperty::Width, 0, &empty, None);
        assert!(mixed.is_mixed());
        assert_eq!(mixed.value(), None);
    }

    #[test]
    fn the_diamond_is_mixed_when_only_some_components_are_keyed() {
        let mut inspector = Inspector::new(1000);
        inspector.seek(100.0);
        let both = [track(&[(100, 1.0)]), track(&[(100, 2.0)])];
        assert_eq!(inspector.key_state(&both), KeyState::Keyed);
        assert!(inspector.key_state(&both).has_key());
        let one = [track(&[(100, 1.0)]), track(&[])];
        assert!(inspector.key_state(&one).is_mixed());
        assert_eq!(inspector.key_state(&[track(&[])]), KeyState::Unkeyed);
    }

    #[test]
    fn a_colour_field_shows_no_number_but_keeps_its_key() {
        let mut inspector = Inspector::new(1000);
        inspector.seek(100.0);
        let tracks = [track(&[(100, 1.0)])];
        let reading = inspector.reading(AnimProperty::GradientStopColor(0), 0, &tracks, None);
        assert!(reading.value().is_none());
        assert!(reading.is_keyed());
    }

    #[test]
    fn each_edit_runs_exactly_one_command() {
        let mut inspector = Inspector::new(1000);
        inspector.seek(250.0);
        let set = inspector.field_edit(AnimProperty::Opacity, 0, 50.0);
        assert_eq!(
            set,
            InspectorCommand::SetKey {
                property: AnimProperty::Opacity,
                component: 0,
                time_ms: 250,
                value: 0.5,
            }
        );
        assert_eq!(set.property(), AnimProperty::Opacity);
        assert_eq!(set.time_ms(), 250);

        let keyed = [track(&[(250, 1.0)])];
        assert_eq!(
            inspector.diamond_edit(AnimProperty::Opacity, &keyed),
            InspectorCommand::RemoveKey {
                property: AnimProperty::Opacity,
                time_ms: 250,
            }
        );
        let unkeyed = [track(&[(0, 1.0)])];
        assert_eq!(
            inspector.diamond_edit(AnimProperty::Opacity, &unkeyed),
            InspectorCommand::AddKey {
                property: AnimProperty::Opacity,
                time_ms: 250,
            }
        );
    }

    #[test]
    fn gradient_handles_and_stops_show_as_percentages() {
        let inspector = Inspector::new(1000);
        let handle = [track(&[(0, 0.25)]), track(&[(0, 0.5)])];
        assert!(close(
            inspector
                .reading(AnimProperty::GradientStart, 0, &handle, None)
                .value(),
            25.0
        ));
        assert_eq!(
            inspector.field_edit(AnimProperty::GradientStart, 1, 50.0),
            InspectorCommand::SetKey {
                property: AnimProperty::GradientStart,
                component: 1,
                time_ms: 0,
                value: 0.5,
            }
        );
        let stop = [track(&[(0, 0.4)])];
        assert!(close(
            inspector
                .reading(AnimProperty::GradientStopPosition(0), 0, &stop, None)
                .value(),
            40.0
        ));
    }

    #[test]
    fn durations_and_delays_parse_from_text() {
        assert_eq!(parse_time_ms("300ms"), Some(300));
        assert_eq!(parse_time_ms("0.3s"), Some(300));
        assert_eq!(parse_time_ms(" 1s "), Some(1000));
        assert_eq!(parse_time_ms("150"), Some(150));
        assert_eq!(parse_time_ms("0"), Some(0));
        for bad in ["", "abc", "-5ms", "1s2", "NaN", "infinity"] {
            assert_eq!(parse_time_ms(bad), None, "{bad:?}");
        }
        assert_eq!(
            parse_clip_field(ClipField::Duration, "2s"),
            Some(ClipEdit::Duration(2000))
        );
        assert_eq!(
            parse_clip_field(ClipField::Delay, "250ms"),
            Some(ClipEdit::Delay(250))
        );
        assert_eq!(parse_clip_field(ClipField::Delay, "-1ms"), None);
    }

    #[test]
    fn one_timing_edit_changes_one_setting() {
        let mut timing = ClipTiming::new();
        assert_eq!(
            timing.text(ClipField::Duration),
            format!("{}ms", ClipTiming::DEFAULT_DURATION_MS)
        );
        assert_eq!(timing.delay_ms(), 0);
        assert_eq!(timing.iterations(), 1.0);
        assert_eq!(timing.easing(), Ease::Linear);

        let edit = parse_clip_field(ClipField::Duration, "2s").expect("a duration");
        timing.apply(edit);
        assert_eq!(timing.duration_ms(), 2000);
        assert_eq!(timing.delay_ms(), 0);

        let mut inspector = Inspector::new(1000);
        assert_eq!(
            inspector.edit_timing(ClipField::Delay, "500ms"),
            Some(ClipEdit::Delay(500))
        );
        assert_eq!(inspector.timing().delay_ms(), 500);
        assert_eq!(
            inspector.timing().duration_ms(),
            ClipTiming::DEFAULT_DURATION_MS
        );
        assert_eq!(inspector.edit_timing(ClipField::Delay, "soon"), None);
        assert_eq!(inspector.timing().delay_ms(), 500);
    }

    #[test]
    fn the_other_rows_parse_their_labels() {
        assert_eq!(
            parse_clip_field(ClipField::Easing, "linear"),
            Some(ClipEdit::Easing(Ease::Linear))
        );
        assert_eq!(
            parse_clip_field(ClipField::Direction, "alternate reverse"),
            Some(ClipEdit::Direction(Direction::AlternateReverse))
        );
        assert_eq!(
            parse_clip_field(ClipField::Iterations, "infinite"),
            Some(ClipEdit::Iterations(f32::INFINITY))
        );
        assert_eq!(
            parse_clip_field(ClipField::Iterations, "3"),
            Some(ClipEdit::Iterations(3.0))
        );
        assert_eq!(parse_clip_field(ClipField::Iterations, "0"), None);
        assert_eq!(
            parse_clip_field(ClipField::Fill, "both"),
            Some(ClipEdit::Fill(FillMode::Both))
        );
        assert_eq!(parse_clip_field(ClipField::Fill, "sometimes"), None);

        // Every row's shown text parses back to an edit.
        let timing = ClipTiming::new();
        for field in ClipField::ALL {
            let text = timing.text(field);
            assert!(
                parse_clip_field(field, &text).is_some(),
                "{field:?} shows {text:?}"
            );
        }
    }

    #[test]
    fn the_key_time_is_the_playhead_in_whole_milliseconds() {
        let mut inspector = Inspector::new(1000);
        inspector.seek(99.7);
        assert_eq!(inspector.key_time(), 99);
        inspector.seek(-5.0);
        assert_eq!(inspector.key_time(), 0);
        assert_eq!(inspector.playback().duration_ms(), 1000);
    }

    #[test]
    fn every_property_has_a_section_and_a_label_per_component() {
        let properties = [
            AnimProperty::Position,
            AnimProperty::Scale,
            AnimProperty::Rotation,
            AnimProperty::Width,
            AnimProperty::Height,
            AnimProperty::Opacity,
            AnimProperty::CornerRadius,
            AnimProperty::FontSize,
            AnimProperty::LineHeight,
            AnimProperty::LetterSpacing,
            AnimProperty::GradientStopPosition(0),
            AnimProperty::GradientStopColor(0),
            AnimProperty::GradientStart,
            AnimProperty::GradientEnd,
            AnimProperty::GradientWidth,
        ];
        for property in properties {
            assert!(!property.name().is_empty(), "{property:?}");
            assert!(!property.label().is_empty(), "{property:?}");
            assert!(Section::ALL.contains(&property.section()), "{property:?}");
            for index in 0..property.components() {
                assert!(
                    !property.component_label(index).is_empty() || property.is_color(),
                    "{property:?} component {index}"
                );
            }
        }
        assert_eq!(AnimProperty::GradientStopPosition(3).stop(), Some(3));
        assert_eq!(AnimProperty::Position.stop(), None);
    }

    // --- the timeline drawing ----------------------------------------------

    mod drawing {
        use gpui::{
            div, point, px, size, Context, IntoElement, ParentElement, Render, Styled,
            TestAppContext,
        };

        use super::super::{
            keyframe_x, lane_center, lane_top, playhead_x, ruler_ticks, tick_step, Keyframe,
            Playback, Tick, TimeAxis, TimelineRow, TimelineScene, TimelineView, Track, LABEL_W,
            ROW_H, RULER_H,
        };

        #[test]
        fn the_ruler_steps_in_round_spacings() {
            let axis = TimeAxis::new(0.0, 1.0);
            assert_eq!(tick_step(&axis), 100, "56 pt apart at 1 pt/ms");
            assert_eq!(tick_step(&axis.with_zoom(10.0)), 10, "5.6 pt apart");
            assert_eq!(tick_step(&TimeAxis::new(0.0, 0.01)), 10000, "5600 pt apart");
        }

        #[test]
        fn the_ruler_marks_major_and_minor_ticks() {
            let axis = TimeAxis::new(0.0, 1.0);
            let ticks = ruler_ticks(&axis, 1000, 0.0, 1000.0);
            assert_eq!(
                ticks[0],
                Tick {
                    time_ms: 0,
                    x: 0.0,
                    major: true,
                },
                "the first tick is time zero"
            );
            assert_eq!(
                ticks[1],
                Tick {
                    time_ms: 20,
                    x: 20.0,
                    major: false,
                },
                "a minor every 20 ms"
            );
            assert_eq!(
                ticks[5],
                Tick {
                    time_ms: 100,
                    x: 100.0,
                    major: true,
                },
                "a major every 100 ms"
            );
            assert_eq!(ticks.iter().filter(|t| t.major).count(), 11);
            assert_eq!(
                ruler_ticks(&axis, 1000, 95.0, 105.0),
                [Tick {
                    time_ms: 100,
                    x: 100.0,
                    major: true,
                }],
                "only the ticks inside the window"
            );
        }

        #[test]
        fn a_keyframe_sits_at_its_time_on_the_axis() {
            let axis = TimeAxis::new(100.0, 2.0);
            assert_eq!(keyframe_x(&axis, &Keyframe::new(250, 0.5)), 600.0);
            let mut scrolled = axis;
            scrolled.scroll_by(50.0);
            assert_eq!(
                keyframe_x(&scrolled, &Keyframe::new(250, 0.5)),
                550.0,
                "scrolling moves the diamond with the axis"
            );
        }

        #[test]
        fn the_playhead_sits_at_its_time_on_the_axis() {
            let axis = TimeAxis::new(20.0, 1.0).with_zoom(2.0);
            let mut playback = Playback::new(1000);
            playback.seek(300.0);
            assert_eq!(playhead_x(&axis, &playback), 620.0);
            playback.seek(5000.0);
            assert_eq!(
                playhead_x(&axis, &playback),
                2020.0,
                "the playhead stays inside the duration"
            );
        }

        #[test]
        fn lanes_stack_a_row_at_a_time_under_the_ruler() {
            assert_eq!(lane_top(0), RULER_H);
            assert_eq!(lane_center(0), RULER_H + ROW_H / 2.0);
            assert_eq!(lane_top(2) - lane_top(1), ROW_H);
            let scene = TimelineScene::fitted(
                vec![
                    TimelineRow::new("Position", Track::new()),
                    TimelineRow::new("Opacity", Track::new()),
                ],
                Playback::new(2000),
                640.0,
            );
            assert_eq!(
                scene.axis.origin_x(),
                LABEL_W,
                "time zero starts after the labels"
            );
            assert_eq!(scene.axis.pt_per_ms(), (640.0 - LABEL_W) / 2000.0);
            assert_eq!(scene.height(), RULER_H + 2.0 * ROW_H);
        }

        /// The timeline in a window of its own.
        struct TimelineTestView {
            scene: TimelineScene,
        }

        impl Render for TimelineTestView {
            fn render(
                &mut self,
                _window: &mut gpui::Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div()
                    .w(px(600.0))
                    .h(px(200.0))
                    .child(TimelineView::of(self.scene.clone()).element())
            }
        }

        #[gpui::test]
        fn the_timeline_is_drawn_in_the_window(cx: &mut TestAppContext) {
            let scene = TimelineScene::fitted(
                vec![TimelineRow::new(
                    "Opacity",
                    Track::from_keys([Keyframe::new(0, 0.0), Keyframe::new(500, 1.0)]),
                )],
                Playback::new(1000),
                600.0,
            );
            let (view, window) =
                crate::engine::ui::test_window(cx, move |_, _cx| TimelineTestView { scene });
            window.draw(
                point(px(0.0), px(0.0)),
                size(px(600.0), px(200.0)),
                |_, _| view.clone().into_any_element(),
            );
            window.run_until_parked();
            let bounds = window
                .debug_bounds("motion-timeline")
                .expect("the timeline is laid out");
            assert_eq!(
                (f32::from(bounds.size.width), f32::from(bounds.size.height)),
                (600.0, 200.0),
                "the timeline fills the window it is drawn in"
            );
        }
    }
}

#[cfg(test)]
mod sound_tests {
    use super::{Keyframe, Playback, SoundEvent, SoundMarker, SoundMarkerKind, SoundTrack, Track};

    /// A sound's end is exclusive, so two sounds meeting at a time sound once there, from the
    /// one that starts.
    #[test]
    fn a_boundary_between_sounds_belongs_to_the_one_that_starts_there() {
        let sounds = SoundTrack::from_events([
            SoundEvent::new("first", 100, 200),
            SoundEvent::new("second", 300, 200),
        ]);
        assert!(sounds.events()[0].is_active_at(299.999));
        assert!(
            !sounds.events()[0].is_active_at(300.0),
            "its end is exclusive"
        );
        assert!(sounds.events()[1].is_active_at(300.0));
        let at_boundary: Vec<&str> = sounds
            .active_at(300.0)
            .map(|(event, _)| event.source.as_str())
            .collect();
        assert_eq!(at_boundary, ["second"]);
    }

    /// The reference's `a_track_sounds_only_over_its_span_at_its_volume`: a trimmed, quiet
    /// event is heard only across its span, at its volume, mapped into its file.
    #[test]
    fn a_sound_sounds_only_over_its_span_at_its_volume() {
        let mut event = SoundEvent::new("a", 10, 50);
        event.trim_out_ms = 20;
        event.set_volume(0.5);
        assert_eq!(event.span_ms(), (10, 30));
        assert_eq!(event.source_ms(9.0), None, "quiet before its start");
        assert_eq!(event.source_ms(10.0), Some(0.0));
        assert_eq!(event.source_ms(29.0), Some(19.0));
        assert_eq!(event.source_ms(30.0), None, "quiet after its trimmed end");
        assert_eq!(event.gain_at(19.0), 0.5, "at half volume over its span");
        assert_eq!(event.gain_at(9.0), 0.0);
    }

    /// A muted sound keeps its place, its level and its markers, and adds nothing to the level.
    #[test]
    fn a_muted_sound_is_silent_but_keeps_its_markers() {
        let mut sounds = SoundTrack::from_events([SoundEvent::new("a", 0, 100)]);
        sounds.set_volume(0, 0.8);
        assert_eq!(sounds.level_at(50.0), 0.8);
        sounds.set_enabled(0, false);
        assert_eq!(sounds.level_at(50.0), 0.0);
        assert_eq!(
            sounds.markers(),
            [
                SoundMarker {
                    time_ms: 0,
                    kind: SoundMarkerKind::Start,
                },
                SoundMarker {
                    time_ms: 100,
                    kind: SoundMarkerKind::End,
                },
            ]
        );
        assert_eq!(sounds.events()[0].volume, 0.8, "the level is kept");
    }

    /// Overlapping sounds add up, kept within full scale (the reference's
    /// `tracks_add_up_without_clipping_past_full_scale`).
    #[test]
    fn overlapping_sounds_add_up_without_clipping_past_full_scale() {
        let sounds = SoundTrack::from_events([
            SoundEvent::new("a", 0, 100).with_volume(0.7),
            SoundEvent::new("b", 0, 100).with_volume(0.7),
        ]);
        assert_eq!(sounds.level_at(50.0), 1.0);
        assert_eq!(sounds.level_at(150.0), 0.0);
    }

    /// A level stays within full scale whatever it is set to.
    #[test]
    fn a_level_is_kept_within_full_scale() {
        let mut event = SoundEvent::new("a", 0, 10);
        event.set_volume(2.5);
        assert_eq!(event.volume, 1.0);
        event.set_volume(-1.0);
        assert_eq!(event.volume, 0.0);
        event.set_volume(f32::NAN);
        assert_eq!(event.volume, 0.0);
    }

    /// Sounds scheduled over a track's segments meet at its keyframes: each covers exactly its
    /// segment, and one sounds at a boundary, not two.
    #[test]
    fn sounds_over_a_tracks_segments_meet_at_its_boundaries() {
        let track = Track::from_keys([
            Keyframe::new(100, 0.0),
            Keyframe::new(300, 0.0),
            Keyframe::new(600, 0.0),
        ]);
        let sounds =
            SoundTrack::from_events(track.segments().map(|s| SoundEvent::over_segment(&s, "a")));
        assert_eq!(
            sounds
                .events()
                .iter()
                .map(SoundEvent::span_ms)
                .collect::<Vec<_>>(),
            [(100, 300), (300, 600)]
        );
        assert_eq!(sounds.active_at(100.0).count(), 1);
        assert_eq!(sounds.active_at(299.0).count(), 1);
        assert_eq!(sounds.active_at(300.0).count(), 1, "the second one");
        assert_eq!(sounds.active_at(600.0).count(), 0, "past the last segment");
    }

    /// The playhead picks the sounds under it as it moves, and the end of a sound is exclusive.
    #[test]
    fn the_playhead_picks_the_sounds_under_it() {
        let sounds = SoundTrack::from_events([SoundEvent::new("a", 100, 100)]);
        let mut playback = Playback::new(300);
        playback.seek(99.0);
        assert_eq!(sounds.active_at_playhead(&playback).count(), 0);
        playback.seek(100.0);
        assert_eq!(
            sounds
                .active_at_playhead(&playback)
                .map(|(_, at)| at)
                .collect::<Vec<_>>(),
            [0.0]
        );
        playback.play();
        playback.advance(100.0);
        assert_eq!(playback.time_ms(), 200.0);
        assert_eq!(
            sounds.active_at_playhead(&playback).count(),
            0,
            "its end is exclusive"
        );
    }

    /// Markers mark every sound's start and end once, in timeline order, a start before an end
    /// at the same time.
    #[test]
    fn markers_from_a_track_mark_every_sound_boundary() {
        let sounds = SoundTrack::from_events([
            SoundEvent::new("a", 100, 200),
            SoundEvent::new("b", 300, 100),
            SoundEvent::new("c", 300, 100),
        ]);
        assert_eq!(
            sounds.markers(),
            [
                SoundMarker {
                    time_ms: 100,
                    kind: SoundMarkerKind::Start,
                },
                SoundMarker {
                    time_ms: 300,
                    kind: SoundMarkerKind::Start,
                },
                SoundMarker {
                    time_ms: 300,
                    kind: SoundMarkerKind::End,
                },
                SoundMarker {
                    time_ms: 400,
                    kind: SoundMarkerKind::End,
                },
            ]
        );
    }
}
