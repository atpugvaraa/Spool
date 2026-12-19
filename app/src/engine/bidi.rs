//! Names in right-to-left and mixed-direction scripts (Hebrew, Arabic…) in the panels: layer, page,
//! style, component and file names.
//!
//! Ported from figcraft's `ui-egui/src/bidi.rs`. There egui shapes the logical (typing-order) text
//! with the Unicode bidirectional algorithm (UAX #9), lays every run out in visual order, joins
//! Arabic letters through the font's OpenType features, mirrors brackets, and keeps one glyph per
//! char so that caret, selection and click offsets stay logical.
//!
//! Spool's panels are GPUI, which shapes text but leaves the bidi reordering to the caller, so the
//! reordering is the engine's ([`figcraft_text::display`], the same UAX #9 pass the canvas text
//! uses) and this module is the panels' entry point to it: a logical name in, the shown line and
//! its runs out, with caret, hit and selection offsets that stay logical. A name is elided at its
//! visual end, which is the left end of a right-to-left name.
//!
//! The reference's [`SCRIPT_SAMPLES`] and [`SCRIPT_FAMILIES`] are kept: the scripts the UI's own
//! fonts may lack and the system families that draw them, in order of preference. The reference
//! turns them into egui font data (`script_fallbacks`); GPUI takes system faces through font-kit
//! at startup, so there is nothing to install here.

use std::ops::Range;

use figcraft_text::display::{self, VisualLine};

/// One letter per script the UI's own fonts may lack: Hebrew, Arabic, Ethiopic, Devanagari,
/// Gurmukhi, Gujarati, Tamil, Telugu, Kannada, Malayalam, Sinhala, Lao, Myanmar, Khmer, Armenian
/// and Georgian. The shaper selects the joined contextual forms itself. Bengali and Thai are not
/// here: the CJK module picks their faces, in its own order of preference, after this list.
pub const SCRIPT_SAMPLES: [char; 16] = [
    '\u{05D0}', '\u{0628}', '\u{1200}', '\u{0915}', '\u{0A15}', '\u{0A95}', '\u{0B95}', '\u{0C15}',
    '\u{0C95}', '\u{0D15}', '\u{0D9A}', '\u{0E81}', '\u{1000}', '\u{1780}', '\u{0531}', '\u{10D0}',
];

/// System families that draw those scripts, in order of preference: the first installed one that
/// has a script's letter is taken, so a family covering several scripts (Segoe UI, Nirmala UI,
/// Kohinoor, Noto Sans) joins once. Windows, macOS and the common Linux fonts for each script.
pub const SCRIPT_FAMILIES: [&str; 46] = [
    // Hebrew and Arabic.
    "Segoe UI",
    "Arial",
    "Tahoma",
    "Noto Sans Hebrew",
    "Noto Sans Arabic",
    "Arial Hebrew",
    "Geeza Pro",
    "Lucida Grande",
    "DejaVu Sans",
    "FreeSans",
    "Noto Sans",
    // Ethiopic (#2014).
    "Ebrima",
    "Nyala",
    "Kefa",
    "Noto Sans Ethiopic",
    "Abyssinica SIL",
    // Devanagari, Gurmukhi, Gujarati, Tamil, Telugu, Kannada, Malayalam and Sinhala.
    "Nirmala UI",
    "Kohinoor Devanagari",
    "Kohinoor Gujarati",
    "Kohinoor Telugu",
    "Gurmukhi MN",
    "Tamil Sangam MN",
    "Kannada Sangam MN",
    "Malayalam Sangam MN",
    "Sinhala Sangam MN",
    "Noto Sans Devanagari",
    "Noto Sans Gurmukhi",
    "Noto Sans Gujarati",
    "Noto Sans Tamil",
    "Noto Sans Telugu",
    "Noto Sans Kannada",
    "Noto Sans Malayalam",
    "Noto Sans Sinhala",
    "Lohit Devanagari",
    // Lao, Myanmar and Khmer.
    "Leelawadee UI",
    "Lao Sangam MN",
    "Myanmar Text",
    "Myanmar Sangam MN",
    "Khmer Sangam MN",
    "Noto Sans Lao",
    "Noto Sans Myanmar",
    "Noto Sans Khmer",
    // Armenian and Georgian.
    "Sylfaen",
    "Mshtakan",
    "Noto Sans Armenian",
    "Noto Sans Georgian",
];

/// Which way a stretch of text reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    LeftToRight,
    RightToLeft,
}

impl Direction {
    /// The direction of a bidi level (odd levels run right to left).
    pub fn of_level(level: u8) -> Self {
        if level.is_multiple_of(2) {
            Self::LeftToRight
        } else {
            Self::RightToLeft
        }
    }

    /// Whether it reads right to left.
    pub fn is_rtl(self) -> bool {
        self == Self::RightToLeft
    }
}

/// Which way a caret moves on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Left,
    Right,
}

/// One maximal stretch of the shown line that reads one way, left to right.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// Chars of the shown text ([`VisualLine::text`]) it draws.
    pub shown: Range<usize>,
    /// Its clusters in [`VisualLine::clusters`], left to right.
    pub clusters: Range<usize>,
    /// Which way it reads.
    pub direction: Direction,
}

/// A name's painted rectangle: its top-left corner and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Whether `text` has anything that reads right to left (else it shows as written).
pub fn has_rtl(text: &str) -> bool {
    display::has_rtl(text)
}

/// `text` as one line in display order: the shown text, its clusters (each keeping the logical
/// chars it shows), the paragraph direction and the logical length. Line breaks show as spaces.
pub fn visual_line(text: &str) -> VisualLine {
    display::visual_line(text)
}

/// `text` cut to the longest start that `fits`, with an ellipsis after it: at the row's visual end,
/// the left end of a right-to-left name. `text` itself when it fits.
pub fn elide(text: &str, fits: impl Fn(&VisualLine) -> bool) -> VisualLine {
    display::elide(text, fits)
}

/// The direction the paragraph reads: the first strong character's, or left to right when none.
pub fn paragraph_direction(line: &VisualLine) -> Direction {
    if line.rtl_para {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    }
}

/// [`visual_line`]'s clusters split into maximal runs reading one way, left to right.
pub fn runs(line: &VisualLine) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for (i, cluster) in line.clusters.iter().enumerate() {
        let direction = if cluster.rtl {
            Direction::RightToLeft
        } else {
            Direction::LeftToRight
        };
        match runs.last_mut() {
            Some(run) if run.direction == direction => {
                run.shown.end = cluster.shown.end;
                run.clusters.end = i + 1;
            }
            _ => runs.push(Run {
                shown: cluster.shown.clone(),
                clusters: i..i + 1,
                direction,
            }),
        }
    }
    runs
}

/// Where a name of `width` × `height` is painted when its row starts at `start_x` and is centred
/// on `center_y`: its left end at `start_x`, or its right end there in a mirrored (right-to-left)
/// row.
pub fn name_placement(
    start_x: f32,
    center_y: f32,
    width: f32,
    height: f32,
    direction: Direction,
) -> Placement {
    let x = match direction {
        Direction::LeftToRight => start_x,
        Direction::RightToLeft => start_x - width,
    };
    Placement {
        x,
        y: center_y - height / 2.0,
        width,
        height,
    }
}

/// The x of the caret before logical char `i` (`line.len` is the end), given each shown cluster's
/// left and right x. It sits at the leading edge of the char after it: the right edge in a
/// right-to-left run.
pub fn caret_x(line: &VisualLine, i: usize, edges: &[(f32, f32)]) -> f32 {
    line.caret_x(i, &edges64(edges)) as f32
}

/// The logical caret nearest to `x` on screen, given each shown cluster's left and right x.
pub fn caret_at(line: &VisualLine, x: f32, edges: &[(f32, f32)]) -> usize {
    line.hit(f64::from(x), &edges64(edges))
}

/// The caret one step left or right of `i` on screen, reported as a logical offset: `i` at the
/// line's edge.
pub fn step(line: &VisualLine, i: usize, step: Step, edges: &[(f32, f32)]) -> usize {
    line.step(i, step == Step::Right, &edges64(edges))
}

/// The x spans covering logical chars `a..b`, left to right; a selection across direction runs can
/// be several spans.
pub fn selection(line: &VisualLine, a: usize, b: usize, edges: &[(f32, f32)]) -> Vec<(f32, f32)> {
    line.selection(a, b, &edges64(edges))
        .into_iter()
        .map(|(left, right)| (left as f32, right as f32))
        .collect()
}

/// [`VisualLine`] measures in f64; the UI measures in f32 (GPUI pixels).
fn edges64(edges: &[(f32, f32)]) -> Vec<(f64, f64)> {
    edges
        .iter()
        .map(|&(left, right)| (f64::from(left), f64::from(right)))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::{
        caret_at, caret_x, elide, has_rtl, name_placement, paragraph_direction, runs, selection,
        step, visual_line, Direction, Placement, Step, SCRIPT_FAMILIES, SCRIPT_SAMPLES,
    };

    /// Each shown cluster one unit wide, left to right.
    fn unit_edges(line: &super::VisualLine) -> Vec<(f32, f32)> {
        (0..line.clusters.len())
            .map(|i| (i as f32, i as f32 + 1.0))
            .collect()
    }

    #[test]
    fn script_samples_and_families_are_distinct() {
        assert_eq!(SCRIPT_SAMPLES.len(), 16);
        let samples: BTreeSet<char> = SCRIPT_SAMPLES.into_iter().collect();
        assert_eq!(samples.len(), SCRIPT_SAMPLES.len(), "one sample per script");
        assert!(SCRIPT_SAMPLES.iter().all(|c| !c.is_ascii()));
        assert_eq!(SCRIPT_FAMILIES.len(), 46);
        let families: BTreeSet<&str> = SCRIPT_FAMILIES.into_iter().collect();
        assert_eq!(families.len(), SCRIPT_FAMILIES.len(), "a family joins once");
        assert!(SCRIPT_FAMILIES.iter().all(|f| !f.is_empty()));
    }

    #[test]
    fn latin_names_show_as_written() {
        let line = visual_line("Frame");
        assert_eq!(line.text, "Frame");
        assert_eq!(line.len, 5);
        assert!(!line.rtl_para);
        assert_eq!(paragraph_direction(&line), Direction::LeftToRight);
        assert!(!has_rtl("Frame"));
        assert_eq!(
            runs(&line),
            vec![super::Run {
                shown: 0..5,
                clusters: 0..5,
                direction: Direction::LeftToRight,
            }]
        );
    }

    #[test]
    fn hebrew_names_keep_their_logical_text() {
        let line = visual_line("שלום");
        assert_eq!(line.text, "םולש", "the shown line is visual order");
        assert_eq!(line.len, 4, "the logical length is unchanged");
        assert!(line.rtl_para);
        assert_eq!(paragraph_direction(&line), Direction::RightToLeft);
        assert!(has_rtl("שלום"));
        // Clusters keep the logical range they show, right to left.
        let logical: Vec<std::ops::Range<usize>> =
            line.clusters.iter().map(|c| c.logical.clone()).collect();
        assert_eq!(logical, vec![3..4, 2..3, 1..2, 0..1]);
        assert!(line.clusters.iter().all(|c| c.rtl));
        assert_eq!(
            runs(&line),
            vec![super::Run {
                shown: 0..4,
                clusters: 0..4,
                direction: Direction::RightToLeft,
            }]
        );
    }

    #[test]
    fn arabic_keeps_its_logical_letters() {
        let line = visual_line("كتاب");
        assert_eq!(line.len, 4);
        assert!(line.rtl_para);
        assert_eq!(line.text.chars().count(), 4);
        let logical: Vec<std::ops::Range<usize>> =
            line.clusters.iter().map(|c| c.logical.clone()).collect();
        assert_eq!(logical, vec![3..4, 2..3, 1..2, 0..1]);
    }

    #[test]
    fn mixed_directions_split_into_runs() {
        let text = "abc אבג (1)";
        let line = visual_line(text);
        assert_eq!(line.len, text.chars().count());
        assert!(!line.rtl_para, "the first strong character is Latin");
        let runs = runs(&line);
        assert!(runs.len() >= 3, "a mixed row has several runs");
        let (mut shown, mut clusters) = (0, 0);
        for run in &runs {
            assert_eq!(run.shown.start, shown, "runs tile the shown text");
            assert_eq!(run.clusters.start, clusters, "runs tile the clusters");
            for cluster in &line.clusters[run.clusters.clone()] {
                assert_eq!(cluster.rtl, run.direction.is_rtl());
            }
            shown = run.shown.end;
            clusters = run.clusters.end;
        }
        assert_eq!(shown, line.text.chars().count());
        assert_eq!(clusters, line.clusters.len());
        assert!(
            runs.windows(2)
                .all(|pair| pair[0].direction != pair[1].direction),
            "runs are maximal: {runs:?}"
        );
        assert_eq!(
            runs.first().map(|r| r.direction),
            Some(Direction::LeftToRight)
        );
    }

    #[test]
    fn brackets_mirror_in_right_to_left_runs() {
        // Logical: ع0 د1 د2 ␠3 (4 1(5) 2(6) 3(7) )8 ␠9 ه10 ن11 ا12
        let text = "عدد (123) هنا";
        let line = visual_line(text);
        assert!(line.rtl_para);
        let shown_of = |logical: usize| -> char {
            let cluster = line
                .clusters
                .iter()
                .find(|c| c.logical.contains(&logical))
                .expect("a cluster for every logical char");
            line.text
                .chars()
                .nth(cluster.shown.start)
                .expect("a shown char")
        };
        assert_eq!(shown_of(4), ')', "the logical ( is drawn as ) on the right");
        assert_eq!(shown_of(8), '(', "the logical ) is drawn as ( on the left");
        assert!(
            line.text.contains("123"),
            "digits keep their order: {}",
            line.text
        );
    }

    #[test]
    fn invisible_bidi_controls_steer_without_showing() {
        // A right-to-left mark sets the paragraph direction and shows nothing.
        let line = visual_line("\u{200F}שלום");
        assert!(line.rtl_para);
        assert_eq!(line.len, 5, "the mark is a logical char");
        assert_eq!(line.text, "םולש", "the mark draws nothing");
        assert_eq!(
            line.clusters.iter().filter(|c| c.shown.is_empty()).count(),
            1
        );
    }

    #[test]
    fn elision_puts_the_ellipsis_at_the_visual_end() {
        let long = "Rectangle with a rather long name";
        let elided = elide(long, |line| line.text.chars().count() <= 12);
        assert!(elided.text.ends_with('…'), "{}", elided.text);
        assert!(
            long.starts_with(elided.text.trim_end_matches('…')),
            "a left-to-right name keeps its logical start: {}",
            elided.text
        );
        assert!(elided.text.chars().count() <= 12);

        let arabic = "مرحبا بكم في العالم";
        let elided = elide(arabic, |line| line.text.chars().count() <= 8);
        assert!(
            elided.text.starts_with('…'),
            "the ellipsis is at the visual left: {}",
            elided.text
        );
        assert!(elided.rtl_para);
        assert!(elided.len < arabic.chars().count());

        assert_eq!(
            elide("Frame", |_| true).text,
            "Frame",
            "a name that fits is unchanged"
        );
    }

    #[test]
    fn caret_offsets_stay_logical_in_a_right_to_left_name() {
        let line = visual_line("שלום");
        let edges = unit_edges(&line);
        // Logical 0 is the right end, the end of the text the left end.
        for i in 0..=4 {
            assert_eq!(caret_x(&line, i, &edges), 4.0 - i as f32, "caret {i}");
        }
        assert_eq!(
            caret_at(&line, 3.9, &edges),
            0,
            "the visual right end is the logical start"
        );
        assert_eq!(
            caret_at(&line, 0.1, &edges),
            4,
            "the visual left end is the logical end"
        );
        assert_eq!(step(&line, 0, Step::Left, &edges), 1);
        assert_eq!(
            step(&line, 0, Step::Right, &edges),
            0,
            "no caret past the right edge"
        );
        assert_eq!(step(&line, 4, Step::Right, &edges), 3);
    }

    #[test]
    fn caret_moves_visually_with_logical_offsets() {
        // "abc אבג": the Hebrew word's left edge is logical 7, then 6, 5, 4 going right.
        let line = visual_line("abc אבג");
        let edges = unit_edges(&line);
        assert_eq!(caret_x(&line, 3, &edges), 3.0);
        let mut caret = 3;
        let mut xs = vec![caret_x(&line, caret, &edges)];
        for _ in 0..4 {
            caret = step(&line, caret, Step::Right, &edges);
            xs.push(caret_x(&line, caret, &edges));
        }
        assert_eq!(xs, vec![3.0, 4.0, 5.0, 6.0, 7.0], "right moves on screen");
        assert_eq!(
            caret, 4,
            "the last caret is the Hebrew word's logical start"
        );
    }

    #[test]
    fn selections_span_the_logical_range_left_to_right() {
        let line = visual_line("abc אבג");
        let edges = unit_edges(&line);
        assert_eq!(selection(&line, 4, 7, &edges), vec![(4.0, 7.0)]);
        assert_eq!(
            selection(&line, 7, 4, &edges),
            vec![(4.0, 7.0)],
            "order does not matter"
        );
        assert_eq!(selection(&line, 0, 3, &edges), vec![(0.0, 3.0)]);
        assert_eq!(selection(&line, 3, 4, &edges), vec![(3.0, 4.0)]);
        assert_eq!(selection(&line, 0, 7, &edges), vec![(0.0, 7.0)]);
        assert!(selection(&line, 5, 5, &edges).is_empty());
    }

    #[test]
    fn names_start_at_the_row_start_in_a_mirrored_row() {
        assert_eq!(
            name_placement(100.0, 50.0, 40.0, 10.0, Direction::LeftToRight),
            Placement {
                x: 100.0,
                y: 45.0,
                width: 40.0,
                height: 10.0
            }
        );
        assert_eq!(
            name_placement(100.0, 50.0, 40.0, 10.0, Direction::RightToLeft),
            Placement {
                x: 60.0,
                y: 45.0,
                width: 40.0,
                height: 10.0
            },
            "the right end sits at the row start"
        );
    }

    #[test]
    fn odd_levels_read_right_to_left() {
        assert_eq!(Direction::of_level(0), Direction::LeftToRight);
        assert_eq!(Direction::of_level(1), Direction::RightToLeft);
        assert_eq!(Direction::of_level(2), Direction::LeftToRight);
        assert!(Direction::of_level(3).is_rtl());
        assert!(!Direction::of_level(0).is_rtl());
    }
}
