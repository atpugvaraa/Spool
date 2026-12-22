//! Timer music: the loops played while a board's timer runs, made here from a few notes each
//! (no recordings), and the state that decides when one plays.
//!
//! Ported from figcraft's `ui-egui/src/timer_music.rs`, model only. The reference's `sync` (it
//! drives the platform's sound output as the open boards' timers run), `settings` and `button`
//! (the egui popover) are left out: Spool has no GPUI timer-music host and no sound output yet.
//! What is ported is the pure part: [`TimerMusicUi`], the app-wide player and the loops it has
//! already made, and [`make`], which synthesises a loop from a few notes. The play/stop state
//! machine itself is engine-side (`figcraft_engine::timer_music::MusicPlayer`), beside
//! [`Track`], `Cue` and `running_left`.

use std::sync::Arc;

use figcraft_engine::timer_music::{MusicPlayer, Track};

/// Samples a second the loops are made at (the sound output resamples to its own).
pub const RATE: u32 = 48_000;

/// The music's state for the whole app: one loop plays at most, whichever window shows.
#[derive(Default)]
pub struct TimerMusicUi {
    player: MusicPlayer,
    /// Loops already made, kept while the app runs.
    made: Vec<(Track, Arc<[f32]>)>,
}

impl TimerMusicUi {
    /// The loop of `track`, made once and kept.
    pub fn loop_of(&mut self, track: Track) -> Arc<[f32]> {
        if let Some((_, pcm)) = self.made.iter().find(|(t, _)| *t == track) {
            return pcm.clone();
        }
        let pcm: Arc<[f32]> = make(track, RATE).into();
        self.made.push((track, pcm.clone()));
        pcm
    }

    /// The sound output couldn't play the music meant to be heard now.
    pub fn is_silent(&self) -> bool {
        self.player.is_silent()
    }
}

/// A loop of `track` at `rate` samples a second: one channel, peaks within ±0.8, and as long as a
/// whole number of bars, its tails wrapped round to the start so it repeats without a seam.
pub fn make(track: Track, rate: u32) -> Vec<f32> {
    let rate = rate.max(8_000);
    let song = song(track);
    let beat = 60.0 / song.bpm;
    let len = ((song.beats as f32 * beat) * rate as f32).round() as usize;
    let mut out = vec![0.0f32; len.max(1)];
    for n in &song.notes {
        voice(
            &mut out,
            rate,
            n.at * beat,
            n.len * beat,
            n.pitch,
            n.gain,
            n.voice,
        );
    }
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak > 0.0 {
        let k = 0.8 / peak;
        out.iter_mut().for_each(|s| *s *= k);
    }
    out
}

#[derive(Clone, Copy)]
enum Voice {
    /// Soft sustained chords.
    Pad,
    /// A plucked string's quick fall.
    Pluck,
    Bass,
    /// A low thump and a tick of noise: the light beat.
    Kick,
    Tick,
}

struct Note {
    /// When it starts and how long it lasts, in beats.
    at: f32,
    len: f32,
    /// A MIDI note number (60 is middle C).
    pitch: u8,
    gain: f32,
    voice: Voice,
}

struct Song {
    bpm: f32,
    beats: u32,
    notes: Vec<Note>,
}

fn n(at: f32, len: f32, pitch: u8, gain: f32, voice: Voice) -> Note {
    Note {
        at,
        len,
        pitch,
        gain,
        voice,
    }
}

/// The notes of each loop: four bars of four beats over four chords.
fn song(track: Track) -> Song {
    match track {
        Track::Calm => calm(),
        Track::Focus => focus(),
        Track::Upbeat => upbeat(),
    }
}

/// C major 7, A minor 7, F major 7, G6: one chord a bar, a few notes floating over it.
fn calm() -> Song {
    let chords: [[u8; 4]; 4] = [
        [48, 55, 64, 71],
        [45, 52, 60, 67],
        [41, 48, 57, 64],
        [43, 50, 59, 64],
    ];
    let tune: [[u8; 2]; 4] = [[76, 79], [72, 76], [77, 72], [74, 71]];
    let mut notes = Vec::new();
    for (bar, (chord, tune)) in chords.iter().zip(tune).enumerate() {
        let at = bar as f32 * 4.0;
        notes.extend(chord.iter().map(|p| n(at, 4.0, *p, 0.16, Voice::Pad)));
        notes.push(n(at + 1.0, 1.5, tune[0], 0.12, Voice::Pluck));
        notes.push(n(at + 2.5, 1.5, tune[1], 0.10, Voice::Pluck));
    }
    Song {
        bpm: 70.0,
        beats: 16,
        notes,
    }
}

/// A minor, F, C, G picked in eighths over a bass on the first and third beats.
fn focus() -> Song {
    let chords: [[u8; 3]; 4] = [[57, 60, 64], [53, 57, 60], [55, 60, 64], [55, 59, 62]];
    let roots = [45u8, 41, 48, 43];
    // Which chord note each eighth picks; the second half of the bar an octave up.
    let order = [0usize, 1, 2, 1, 0, 2, 1, 2];
    let mut notes = Vec::new();
    for (bar, (chord, root)) in chords.iter().zip(roots).enumerate() {
        let at = bar as f32 * 4.0;
        notes.extend(order.iter().enumerate().map(|(i, k)| {
            n(
                at + i as f32 * 0.5,
                0.9,
                chord[*k] + octave_up(i >= 4),
                0.13,
                Voice::Pluck,
            )
        }));
        notes.push(n(at, 1.8, root, 0.32, Voice::Bass));
        notes.push(n(at + 2.0, 1.8, root, 0.26, Voice::Bass));
        notes.extend(chord.iter().map(|p| n(at, 4.0, *p, 0.05, Voice::Pad)));
    }
    Song {
        bpm: 88.0,
        beats: 16,
        notes,
    }
}

/// F, G, E minor, A minor with a skipping bass, a light beat and a short tune.
fn upbeat() -> Song {
    let chords: [[u8; 3]; 4] = [[65, 69, 72], [67, 71, 74], [64, 67, 71], [69, 72, 76]];
    let roots = [41u8, 43, 40, 45];
    let tune: [[u8; 4]; 4] = [
        [81, 79, 77, 76],
        [74, 76, 79, 76],
        [76, 74, 71, 72],
        [76, 77, 79, 81],
    ];
    let mut notes = Vec::new();
    for (bar, ((chord, root), tune)) in chords.iter().zip(roots).zip(tune).enumerate() {
        let at = bar as f32 * 4.0;
        for beat in 0..4 {
            upbeat_beat(&mut notes, at + beat as f32, beat, chord[beat % 3], root);
        }
        notes.extend(
            tune.iter()
                .enumerate()
                .map(|(i, p)| n(at + i as f32, 0.8, *p, 0.11, Voice::Pluck)),
        );
    }
    Song {
        bpm: 112.0,
        beats: 16,
        notes,
    }
}

/// One beat of [`upbeat`] at `b` beats in: the bass skipping up an octave every other beat, the
/// kick on the first and third, a tick and a chord note on the off-beat.
fn upbeat_beat(notes: &mut Vec<Note>, b: f32, beat: usize, chord_note: u8, root: u8) {
    let even = beat.is_multiple_of(2);
    notes.push(n(b, 0.45, root + octave_up(!even), 0.28, Voice::Bass));
    notes.push(n(b + 0.5, 0.4, root + 7, 0.18, Voice::Bass));
    if even {
        notes.push(n(b, 0.5, 36, 0.5, Voice::Kick));
    }
    notes.push(n(b + 0.5, 0.15, 0, 0.12, Voice::Tick));
    notes.push(n(b + 0.5, 0.5, chord_note, 0.09, Voice::Pluck));
}

/// Twelve semitones when `up`.
fn octave_up(up: bool) -> u8 {
    if up {
        12
    } else {
        0
    }
}

/// The frequency of MIDI note `pitch`.
fn hz(pitch: u8) -> f32 {
    440.0 * 2f32.powf((f32::from(pitch) - 69.0) / 12.0)
}

/// Adds one note to `out`, starting `at` seconds in and lasting `len` seconds; what runs past the
/// end of the loop goes on at its start.
fn voice(out: &mut [f32], rate: u32, at: f32, len: f32, pitch: u8, gain: f32, v: Voice) {
    use std::f32::consts::TAU;
    let total = out.len();
    let sr = rate as f32;
    let start = (at * sr) as usize;
    let f = hz(pitch);
    // How long the sound rings on after the note (seconds).
    let tail = match v {
        Voice::Pad => 1.2,
        Voice::Pluck => 0.6,
        Voice::Bass => 0.2,
        Voice::Kick | Voice::Tick => 0.0,
    };
    // Fading out over the tail once the note is over.
    let release = |t: f32| {
        if t > len {
            (1.0 - (t - len) / tail).max(0.0)
        } else {
            1.0
        }
    };
    let count = ((len + tail) * sr) as usize;
    let mut noise = Hiss::default();
    for i in 0..count.min(total) {
        let t = i as f32 / sr;
        let s = match v {
            Voice::Pad => {
                let attack = (t / 0.5).min(1.0);
                let wave = (TAU * f * t).sin()
                    + 0.3 * (TAU * f * 2.003 * t).sin()
                    + 0.15 * (TAU * f * 0.997 * t).sin();
                wave * attack * release(t) * 0.6
            }
            Voice::Pluck => {
                let env = (-t * 6.0).exp() * (t / 0.004).min(1.0);
                ((TAU * f * t).sin() + 0.4 * (TAU * f * 2.0 * t).sin() * (-t * 10.0).exp()) * env
            }
            Voice::Bass => {
                let env = (t / 0.01).min(1.0) * (-t * 2.5).exp() * release(t);
                ((TAU * f * t).sin() + 0.25 * (TAU * f * 2.0 * t).sin()) * env
            }
            Voice::Kick => {
                // A falling pitch: 110 Hz down to 45.
                let phase = TAU * (45.0 * t + 65.0 * (1.0 - (-t * 30.0).exp()) / 30.0);
                phase.sin() * (-t * 9.0).exp()
            }
            Voice::Tick => noise.sample() * (-t * 60.0).exp() * 0.5,
        };
        let k = (start + i) % total;
        out[k] += s * gain;
    }
}

/// The tick's noise: fixed, the same every time the loop is made, and only its hiss (each sample
/// less the one before).
struct Hiss {
    seed: u32,
    last: f32,
}

impl Default for Hiss {
    fn default() -> Self {
        Self {
            seed: 0x9E37_79B9,
            last: 0.0,
        }
    }
}

impl Hiss {
    fn sample(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        let noise = self.seed as f32 / u32::MAX as f32 * 2.0 - 1.0;
        let hiss = noise - self.last;
        self.last = noise;
        hiss
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_loop_is_heard_and_its_own() {
        let loops: Vec<Vec<f32>> = Track::ALL.iter().map(|t| make(*t, RATE)).collect();
        for (pcm, track) in loops.iter().zip(Track::ALL) {
            let peak = pcm.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(
                peak > 0.1 && peak <= 1.0,
                "{track:?}: audible, never clipped"
            );
            assert!(
                pcm.len() > RATE as usize * 4,
                "{track:?}: long enough not to tire at once"
            );
        }
        assert!(loops[0] != loops[1] && loops[1] != loops[2] && loops[0] != loops[2]);
        // The same loop every time it is made.
        assert!(make(Track::Upbeat, RATE) == loops[2]);
    }

    #[test]
    fn a_loop_is_made_once_and_kept() {
        let mut music = TimerMusicUi::default();
        let calm = music.loop_of(Track::Calm);
        assert_eq!(music.made.len(), 1);
        assert!(
            Arc::ptr_eq(&calm, &music.loop_of(Track::Calm)),
            "the same loop, not made again"
        );
        assert_eq!(music.made.len(), 1, "kept, not made again");
        let focus = music.loop_of(Track::Focus);
        assert!(!Arc::ptr_eq(&calm, &focus), "each track its own loop");
        assert_eq!(music.made.len(), 2);
    }

    #[test]
    fn a_loop_is_made_at_a_sane_rate() {
        // Below 8000 samples a second the loops are made at 8000: a rate of 0 is not a loop of no
        // length, and the same notes land the same way.
        assert!(make(Track::Calm, 0) == make(Track::Calm, 8_000));
    }
}
