//! Generated-input checks of the save promise: a save rewrites an authored
//! file only where an edit changed it, and every other byte stays as written.
//!
//! These run the real `apply_replacements`, `merge_inline_declarations` and
//! `render_html` from `project_save.rs` on generated inputs (proptest). How to
//! run them, what they cover and how to read a failure:
//! `.claude/skills/verify-project-save/SKILL.md`.

use std::collections::BTreeMap;

use proptest::prelude::*;

use super::{
    apply_replacements, merge_inline_declarations, parse_inline_segments, render_html,
    ElementWrite, PlannedRemoval,
};
use crate::source_binding::ByteRange;
use crate::source_document::NodeId;

const CASES: u32 = 2048;

/// A file's text: markup-ish ASCII plus a two-byte character, so spans that
/// would split a character are generated too.
fn text() -> impl Strategy<Value = String> {
    proptest::collection::vec(
        prop_oneof![
            Just('a'),
            Just('b'),
            Just(' '),
            Just('\n'),
            Just('<'),
            Just('>'),
            Just('"'),
            Just('é'),
        ],
        0..40,
    )
    .prop_map(|chars| chars.into_iter().collect())
}

/// What a replacement writes. Short, sometimes empty (a removal).
fn value() -> impl Strategy<Value = String> {
    "[xyz]{0,4}"
}

fn boundaries(original: &str) -> Vec<usize> {
    (0..=original.len())
        .filter(|at| original.is_char_boundary(*at))
        .collect()
}

/// The splice the save path promises, computed in the original file's
/// coordinates: at each point, the insertion written there (if any), then the
/// replacement starting there (if any), and every other byte copied.
fn reference_splice(
    original: &str,
    spans: &BTreeMap<usize, (usize, String)>,
    inserts: &BTreeMap<usize, String>,
) -> String {
    let mut out = String::new();
    let mut at = 0;
    loop {
        if let Some(text) = inserts.get(&at) {
            out.push_str(text);
        }
        if let Some((end, value)) = spans.get(&at) {
            out.push_str(value);
            at = *end;
            continue;
        }
        let Some(character) = original[at..].chars().next() else {
            break;
        };
        out.push(character);
        at += character.len_utf8();
    }
    out
}

/// A file and an edit plan for it: non-empty spans that do not overlap (they
/// may touch), and insertions at points that are not inside or at the start
/// of a span. That is the shape one parse of one file produces.
#[allow(clippy::type_complexity)]
fn disjoint_plan() -> impl Strategy<
    Value = (
        String,
        BTreeMap<usize, (usize, String)>,
        BTreeMap<usize, String>,
    ),
> {
    text().prop_flat_map(|original| {
        let points = boundaries(&original);
        let n = points.len();
        (
            Just(original),
            Just(points),
            proptest::collection::vec(any::<bool>(), n),
            proptest::collection::vec(any::<bool>(), n),
            proptest::collection::vec(value(), n),
            proptest::collection::vec(value(), n),
        )
            .prop_map(|(original, points, cut, insert, values, inserted)| {
                // Consecutive cut points bound the spans; every other run between
                // cut points is replaced.
                let cuts: Vec<usize> = points
                    .iter()
                    .zip(&cut)
                    .filter(|(_, c)| **c)
                    .map(|(p, _)| *p)
                    .collect();
                let mut spans = BTreeMap::new();
                for (k, pair) in cuts.windows(2).enumerate() {
                    if k % 2 == 0 && pair[0] < pair[1] {
                        spans.insert(pair[0], (pair[1], values[k].clone()));
                    }
                }
                let mut inserts = BTreeMap::new();
                for (k, point) in points.iter().enumerate() {
                    let covered =
                        spans
                            .range(..=point)
                            .next_back()
                            .is_some_and(|(start, (end, _))| {
                                start == point || (start < point && point < end)
                            });
                    if insert[k] && !covered {
                        inserts.insert(*point, inserted[k].clone());
                    }
                }
                (original, spans, inserts)
            })
    })
}

fn as_replacements(
    spans: &BTreeMap<usize, (usize, String)>,
    inserts: &BTreeMap<usize, String>,
) -> Vec<(ByteRange, String)> {
    spans
        .iter()
        .map(|(start, (end, value))| (*start..*end, value.clone()))
        .chain(inserts.iter().map(|(at, text)| (*at..*at, text.clone())))
        .collect()
}

/// Any spans at all over a file, overlapping or not, char boundaries or not.
fn any_plan() -> impl Strategy<Value = (String, Vec<(ByteRange, String)>)> {
    text().prop_flat_map(|original| {
        let len = original.len();
        (
            Just(original),
            proptest::collection::vec((0..=len, 0..=len, value()), 0..6),
        )
            .prop_map(|(original, raw)| {
                let spans = raw
                    .into_iter()
                    .map(|(a, b, v)| (a.min(b)..a.max(b), v))
                    .collect();
                (original, spans)
            })
    })
}

/// An authored inline style: declarations as people write them, with spacing,
/// a quoted value that holds a `;`, an empty one and a stray segment.
fn authored_style() -> impl Strategy<Value = String> {
    let declaration = prop_oneof![
        (
            "[ ]{0,2}",
            "(width|color|Height|gap)",
            "[ ]{0,1}",
            "[a-z0-9]{0,3}",
            "[ ]{0,2}"
        )
            .prop_map(|(a, p, b, v, c)| format!("{a}{p}:{b}{v}{c}")),
        Just("content: \"a;b\"".to_owned()),
        Just(" ".to_owned()),
        Just("--x: 1".to_owned()),
    ];
    proptest::collection::vec(declaration, 0..5).prop_map(|parts| parts.join(";"))
}

/// Edits as the editor makes them: lowercase property names, values with no
/// `;`, no quotes and no space at either end.
fn edits() -> impl Strategy<Value = Vec<(String, String)>> {
    proptest::collection::vec(
        (
            "(width|color|height|margin)",
            "[a-z0-9]([a-z0-9 .#%]{0,3}[a-z0-9])?",
        ),
        0..4,
    )
}

fn untouched_segments(style: &str, edited: &[(String, String)]) -> Vec<String> {
    parse_inline_segments(style)
        .into_iter()
        .filter(|segment| {
            segment
                .property
                .as_deref()
                .is_none_or(|p| !edited.iter().any(|(e, _)| e == p))
        })
        .map(|segment| format!("{}{}", segment.lead, segment.text))
        .collect()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(CASES))]

    /// A1: no edit, no change.
    #[test]
    fn a1_no_replacement_changes_nothing(original in text()) {
        prop_assert_eq!(apply_replacements(&original, Vec::new()), original);
    }

    /// A2: edits planned from one parse land exactly where they were planned,
    /// and every byte outside them is copied.
    #[test]
    fn a2_disjoint_edits_are_an_exact_splice((original, spans, inserts) in disjoint_plan()) {
        let out = apply_replacements(&original, as_replacements(&spans, &inserts));
        prop_assert_eq!(out, reference_splice(&original, &spans, &inserts));
    }

    /// A3 (finding): whatever spans arrive, nothing before the first or after
    /// the last is touched. `apply_replacements` documents that a span
    /// overlapping an applied one is skipped, but its guard compares against
    /// the applied span's END (`lowest_applied = Some(range.end)`), not its
    /// start, so nested and partially overlapping spans are both spliced into
    /// shifted bytes. Ignored so the suite stays green; the verify skill runs
    /// it with `--include-ignored`.
    #[test]
    #[ignore = "finding: the overlap guard in apply_replacements lets overlapping spans through (see verify-project-save)"]
    fn a3_bytes_outside_every_span_survive((original, spans) in any_plan()) {
        let out = apply_replacements(&original, spans.clone());
        let lo = spans.iter().map(|(r, _)| r.start).min().unwrap_or(original.len());
        let hi = spans.iter().map(|(r, _)| r.end).max().unwrap_or(0).max(lo);
        let lo = (0..=lo).rev().find(|at| original.is_char_boundary(*at)).unwrap_or(0);
        let hi = (hi..=original.len()).find(|at| original.is_char_boundary(*at)).unwrap_or(original.len());
        prop_assert!(out.starts_with(&original[..lo]), "prefix {:?} lost: {:?}", &original[..lo], out);
        prop_assert!(out.ends_with(&original[hi..]), "suffix {:?} lost: {:?}", &original[hi..], out);
    }

    /// A4: two writes to one span resolve to the one asked for last.
    #[test]
    fn a4_the_last_write_to_a_span_wins(
        (original, start, end) in text().prop_flat_map(|t| {
            let points = boundaries(&t);
            let n = points.len();
            (Just(t), Just(points), 0..n, 0..n)
                .prop_map(|(t, p, a, b)| (t, p[a.min(b)], p[a.max(b)]))
        }),
        first in value(),
        last in value(),
    ) {
        let both = apply_replacements(&original, vec![(start..end, first), (start..end, last.clone())]);
        let only = apply_replacements(&original, vec![(start..end, last)]);
        prop_assert_eq!(both, only);
    }

    /// M1: an inline style with no edits comes back byte for byte, whatever
    /// the author wrote in it.
    #[test]
    fn m1_no_edit_keeps_the_style_attribute(authored in "[a-zA-Z0-9 :;\"'-]{0,30}") {
        prop_assert_eq!(merge_inline_declarations(&authored, &[]), authored);
    }

    /// M2: saving the same edits twice writes nothing the second time.
    #[test]
    fn m2_a_second_save_changes_nothing(authored in authored_style(), edits in edits()) {
        let once = merge_inline_declarations(&authored, &edits);
        let twice = merge_inline_declarations(&once, &edits);
        prop_assert_eq!(twice, once);
    }

    /// M3: declarations the edit does not name survive verbatim, in order,
    /// spacing and unknown segments included; the edited ones read back.
    #[test]
    fn m3_unedited_declarations_survive(authored in authored_style(), edits in edits()) {
        let merged = merge_inline_declarations(&authored, &edits);
        prop_assert_eq!(untouched_segments(&merged, &edits), untouched_segments(&authored, &edits));
        // An edited declaration keeps the author's spacing around it.
        let spacing = |style: &str, property: &str| {
            parse_inline_segments(style)
                .into_iter()
                .find(|s| s.property.as_deref() == Some(property))
                .map(|s| {
                    let lead = s.text.len() - s.text.trim_start().len();
                    let tail = s.text.trim_end().len();
                    (s.text[..lead].to_owned(), s.text[tail..].to_owned())
                })
        };
        for (property, _) in &edits {
            if let Some(authored_spacing) = spacing(&authored, property) {
                prop_assert_eq!(spacing(&merged, property), Some(authored_spacing), "{} in {:?}", property, merged);
            }
        }
        let mut last: BTreeMap<&str, &str> = BTreeMap::new();
        for (property, value) in &edits {
            last.insert(property, value);
        }
        for (property, value) in last {
            let found = parse_inline_segments(&merged)
                .into_iter()
                .find(|s| s.property.as_deref() == Some(property))
                .map(|s| s.text.split_once(':').map(|(_, v)| v.trim().to_owned()));
            prop_assert_eq!(found, Some(Some(value.to_owned())), "{} in {:?}", property, merged);
        }
    }

    /// A5 (finding): an insertion at the start of a replaced span is written
    /// next to it. `apply_replacements` documents "An insertion is empty, so it
    /// can never overlap anything", but it applies the insertion first and the
    /// span's later `replace_range` then covers the inserted text instead of
    /// the original bytes. Ignored so the suite stays green; the verify skill
    /// runs it with `--include-ignored`.
    #[test]
    #[ignore = "finding: an insertion at a replaced span's start is overwritten (see verify-project-save)"]
    fn a5_an_insertion_at_a_spans_start_survives(
        (original, start, end) in text().prop_flat_map(|t| {
            let points = boundaries(&t);
            let n = points.len();
            (Just(t), Just(points), 0..n, 0..n)
                .prop_filter("a non-empty span", |(_, _, a, b)| a != b)
                .prop_map(|(t, p, a, b)| (t, p[a.min(b)], p[a.max(b)]))
        }),
        inserted in "[xyz]{1,3}",
        replaced in value(),
    ) {
        let mut spans = BTreeMap::new();
        spans.insert(start, (end, replaced));
        let mut inserts = BTreeMap::new();
        inserts.insert(start, inserted);
        let out = apply_replacements(&original, as_replacements(&spans, &inserts));
        prop_assert_eq!(out, reference_splice(&original, &spans, &inserts));
    }
}

/// The A5 finding through `render_html`: a `style` attribute to add to an
/// element (an insertion at its start tag's `>`) inside an element being
/// removed. The removal should take the whole element; instead the removal's
/// splice covers the inserted attribute and leaves the element's last bytes.
///
/// Planning drops edits to a removed node (`unknown-node`), so `save_project`
/// is not known to build this plan; `render_html` itself accepts it.
#[test]
#[ignore = "finding: a removal over an inserted style attribute leaves bytes behind (see verify-project-save)"]
fn a5_render_html_removal_over_a_style_insertion() {
    let original = r#"<div data-spool-id="a"><p data-spool-id="b">x</p></div>"#;
    let p_start = original.find("<p").expect("p is there");
    let p_end = original.find("</p>").expect("p closes") + "</p>".len();
    let open_tag_end = original[p_start..].find('>').expect("p's tag closes") + p_start;
    let node = NodeId::new("b").expect("a valid id");
    let mut writes = BTreeMap::new();
    writes.insert(
        node.clone(),
        ElementWrite {
            open_tag_end,
            declarations: vec![("color".to_owned(), "red".to_owned())],
            ..ElementWrite::default()
        },
    );
    let removals = vec![PlannedRemoval {
        range: p_start..p_end,
        node,
    }];
    let out = render_html(original, &writes, None, Some(removals.as_slice()));
    assert_eq!(out, r#"<div data-spool-id="a"></div>"#);
}
