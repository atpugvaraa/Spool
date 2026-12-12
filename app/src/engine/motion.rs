//! Motion: the easing curves and the timeline model behind the editor's motion.
//!
//! Ported from figcraft's `ui-egui/src/motion/*`. Slice in progress.
//!
//! An [`Ease`] maps normalised segment time `t` in `0..=1` to normalised progress (0 at the
//! start value, 1 at the end value). Back and spring curves may leave `0..=1` in between; every
//! curve is exactly 0 at `t = 0` and 1 at `t = 1`.
//!
//! The timeline is the model half only: a [`Track`] of [`Keyframe`]s, the [`Segment`]s between
//! them (each eased by its starting keyframe's [`Ease`]), the [`Playback`] transport (playhead,
//! duration, loop mode) and the [`TimeAxis`] time <-> x mapping with zoom. Drawing it is the next
//! slice: the panel needs the inspector host to be placed, so nothing here paints.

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

#[cfg(test)]
mod tests {
    use super::{
        Ease, Keyframe, LoopMode, MotionCommand, Pick, Playback, SPRING_SETTLE_EPS,
        SpringAlgorithm, StyleMenu, TimeAxis, Track, content_duration_ms, spring_angular_frequency,
        spring_at, spring_damping_ratio, spring_overshoot, spring_settle_secs,
        spring_stiffness_damping, styles, summary,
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
        assert!(
            bezier
                .control_points()
                .is_some_and(|c| c.iter().all(|v| v.is_finite()))
        );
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
