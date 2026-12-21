---
name: verify-project-save
description: Check that Spool's save still rewrites authored HTML/CSS only where an edit changed it and leaves every other byte alone. Use before and after any change to app/src/project_save.rs (apply_replacements, render_html, merge_inline_declarations, parse_inline_segments, write_if_changed, or how the plan builds replacements), and when a save corrupts, duplicates or reformats an authored file.
---

# Verify project save

## The promise

A save rewrites an authored file only where an edit changed it, and leaves every
other byte exactly as the author wrote it. If this breaks, a save corrupts or reformats
the user's own HTML and CSS. Their source is the project's truth (see
`docs/02-document-and-source-model.md`), and no other copy exists.

## How it is checked

The checks use generated inputs. [proptest](https://docs.rs/proptest) runs the real
functions in `app/src/project_save.rs` on 2048 random cases per property and shrinks
any failure to a minimal counterexample. This is not a proof: a pass means no case
broke the property, within the bounds below.

Why proptest and not a proof tool: Kani, the Rust model checker, would have to compile
the `Spool` crate, including GPUI's native macOS dependencies. It is not installed, and
the crate is impractical to build under it. The functions under check are pure string
code, so dense generated inputs find their bugs cheaply. Both findings below were found
this way.

## Run it

From the repo root (`--include-ignored` runs the two findings too):

```sh
cargo test --offline -p Spool save_properties -- --include-ignored
```

The first build of the test binary takes a few minutes; the checks themselves take
under a second. The normal suite (`cargo test --offline`) runs every check except the
two `#[ignore]`d findings.

**Expected result until the findings are fixed:** 6 checks pass and 3 fail: `a3_*`,
`a5_an_insertion_*` and `a5_render_html_*`. Anything else is new.

## The properties

| Id | Property (plain words) | Function | Status |
|---|---|---|---|
| A1 | No edit, no change. | `apply_replacements` | passes |
| A2 | Edits planned from one parse land exactly where planned; every other byte is copied. Plans have non-overlapping spans (touching allowed) and insertions not inside, or at the start of, a span. | `apply_replacements` | passes |
| A3 | Whatever spans arrive, nothing before the first span or after the last one is touched. | `apply_replacements` | **finding** |
| A4 | Two writes to one span resolve to the one asked for last. | `apply_replacements` | passes |
| A5 | An insertion at the start of a replaced span is written next to it, not overwritten. Also checked through `render_html`. | `apply_replacements`, `render_html` | **finding** |
| M1 | An inline `style` with no edits comes back byte for byte. | `merge_inline_declarations` | passes |
| M2 | Saving the same edits twice writes nothing the second time. | `merge_inline_declarations` | passes |
| M3 | Declarations the edit does not name survive verbatim and in order (blank and unknown segments included). Edited ones read back their new value and keep the author's spacing. | `merge_inline_declarations`, `parse_inline_segments` | passes |

### Bounds and assumptions

- Files are up to 40 characters from `a b space newline < > " é`. `é` is two bytes, so
  spans that would split a character are generated too. Values are up to 4 characters.
  A3 has up to 6 arbitrary spans.
- Inline styles are up to 5 declarations: `width`, `color`, `Height` or `gap` with
  random spacing, plus a quoted `content: "a;b"`, a blank segment and a `--x` custom
  property. M1 takes any 30-character string.
- Edits (M2, M3) assume what the editor emits: lowercase property names, and values
  with no `;`, no quotes and no space at either end. A value with a trailing space is
  **not** idempotent under M2: each save adds a space. That is out of scope while
  callers never send one.

### Not covered

- Planning: which replacements `save_project_with` builds from a `SourceEdit` list,
  CSS cascade lookup and `geometry_writes`.
- `write_if_changed` and `write_atomically` (I/O).
- The `lamine.yaml` metadata decision.
- `outermost_only`, `line_start_with_indent`, `style_attribute_value`.

The fixture tests in `project_save.rs` `mod tests` cover these end to end on real
projects, but only for the cases someone wrote.

## Findings (open)

1. **A3: the overlap guard does not guard.** `apply_replacements` documents that "a
   span that partially overlaps another is skipped". It sorts spans by start,
   descending, and stores `lowest_applied = Some(range.end)`. It then skips only when
   `range.end > end`. Every span applied before has a start ≥ this span's start, so an
   overlap is `range.end > <applied start>`. Compared against the applied span's end,
   nested and partial overlaps both get through and are spliced into already-shifted
   bytes.
   - Counterexample: file `"<  "`, spans `0..2 → ""` and `1..2 → ""`. `1..2` is
     applied first (`"< "`), then `0..2` cuts `"< "`, and the author's trailing `" "`,
     which no span covers, is gone (the output is `""`).
   - The doc says one parse cannot produce overlapping spans, so this is a guard that
     fails silently rather than a known path from the editor.
2. **A5: an insertion at, or inside, a replaced span is eaten.** Insertions (empty
   ranges) are sorted with the spans and applied first when they share or exceed the
   span's start. The span's `replace_range` then covers the inserted text and leaves
   that many original bytes behind. Through `render_html`: element `b` gets a new
   `style` attribute (inserted at its start tag's `>`) and is also removed.
   - Input: `<div data-spool-id="a"><p data-spool-id="b">x</p></div>`
   - Expected: `<div data-spool-id="a"></div>`
   - Actual: `<div data-spool-id="a">="color: red">x</p></div>`
   - Not shown reachable from `save_project`: planning reports an edit to a removed
     node as `unknown-node` and does not plan it. `render_html` itself accepts the
     plan.

Both findings are `#[ignore]`d tests with the finding as the reason, so the normal
suite stays green. When one is fixed, remove its `#[ignore]` so it guards from then on,
and update the table and this list.

## Reading a failure

proptest prints `minimal failing input:` followed by the shrunk case.

- **A real bug** is a counterexample you can say in the code's words: "file X, edits
  Y, the save wrote Z instead of W". Report it with that sentence. Do not weaken the
  property or the generator to make it pass, and do not change product code unless
  asked.
- **A modeling error** is one where the generated input is something the editor never
  produces: the assumptions above. Example: an edit value with `;`. Fix the generator
  only if you can point to the code that guarantees the input never happens, and
  record that assumption under Bounds.
- **An intended behaviour change** (say, a save that now normalises spacing on
  purpose) means the property itself changes. Edit it in
  `app/src/project_save_properties.rs`, say why in its doc comment, and update the
  table here.

A property that cannot fail proves nothing. After changing one, break the function it
guards and check that the property fails. The checks were first proven against these
breaks:

| Property | Break that made it fail |
|---|---|
| A1 | `let mut out = original.trim_end().to_owned();` |
| A2 | sort ascending: `ordered.sort_by_key(\|(span, _)\| span.start);` |
| A4 | keep the first write: `by_span.entry(..).or_insert(value);` |
| M1 | join with `segment.text.trim_end()` in `merge_inline_declarations` |
| M2 | never find the existing declaration: `.position(\|_segment\| false)` |
| M3 | drop the author's spacing: `format!("{property}: {value}")` |

Dry run of this skill: sorting by `Reverse(span.end)` instead of `Reverse(span.start)`
made A2 fail (an insertion at a span's end landed at a shifted offset); reverting it
brought the run back to 6 pass, 3 known failures.

Proptest writes failing seeds to `app/proptest-regressions/`. Delete that folder after
a break experiment; seeds from a broken build are noise for the real code.

## Coverage record

| Check | Covers (`app/src/project_save.rs`) |
|---|---|
| A1–A5 | `apply_replacements` |
| A5 (render) | `render_html`, `merge_inline_declarations`, `outermost_only`, `line_start_with_indent` (one fixed case) |
| M1–M3 | `merge_inline_declarations`, `parse_inline_segments`, `segment` |

Harness: `app/src/project_save_properties.rs`, hooked in as
`#[path = "project_save_properties.rs"] mod save_properties;` in `project_save.rs`.
`proptest` is an app dev-dependency (workspace version).

**Sync commit: `da2225b66`.** The checks were last confirmed to describe the functions
above at this commit. If `git log da2225b66..HEAD -- app/src/project_save.rs` shows
changes to a covered function, re-read it against the properties and the
"Not covered" list, rerun the checks, and re-prove any property you touched with a
break. Only then move the sync commit forward to the new HEAD. Moving it without that
review makes this record lie. To bring the verification back in line after changes
that were never rechecked, use `/pstack:maintain-formal-verification-skill`.
