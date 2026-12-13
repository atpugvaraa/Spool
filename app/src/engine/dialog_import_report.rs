//! The import report: what a successful `.fig`, REST JSON or SVG import left out or changed, shown
//! in a dialog window after the file opens, so the notes don't vanish with a toast. An export that
//! left something out (`.fig`, `.jam`, a page file) is reported in the same window.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/import_report.rs`. The model is the reference's;
//! the window is a GPUI element. The higher-limits retry queue waits for Spool's pending-open
//! state.

use serde_json::{json, Value};

use super::i18n::{tr, try_tr};

/// A report stays small even when a damaged input produces many or very long notes.
pub const MAX_NOTES: usize = 500;

/// A single note's longest stored text, in characters.
pub const MAX_NOTE_CHARS: usize = 2_000;

/// The longest file or document name a report carries, in characters.
const MAX_NAME_CHARS: usize = 512;

/// What an import or export left out or changed.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// The file or document's name.
    pub name: String,
    /// How many pages the result holds, when it says.
    pub pages: Option<u64>,
    /// How many layers the result holds, when it says.
    pub layers: Option<u64>,
    /// How many images the result holds, when it says.
    pub images: Option<u64>,
    /// The pages of an imported file were added to the open document.
    pub appended: bool,
    /// An SVG was placed on the current page of the open document.
    pub placed: bool,
    /// The notes are an export's: what the written file left out or changed.
    pub exported: bool,
    /// The document the report belongs to: it goes when that document closes.
    pub uid: u64,
    /// The notes as stored, capped.
    pub notes: Vec<String>,
    /// `notes` as the window shows them, in the UI language (worked out once, not
    /// every frame).
    pub shown: Vec<String>,
    /// How many notes the result had, including those past the cap.
    pub note_count: usize,
}

impl Report {
    /// Only successful `file.open` and `file.import` results with import
    /// `warnings` create a report; a native file's `repairs` are shown by the
    /// engine's own message, and an SVG opened without notes has nothing to
    /// report. `params` are the command's, for the file's name.
    pub fn from_result(command: &str, params: &Value, result: &Value) -> Option<Self> {
        if !matches!(
            command,
            "file.open"
                | "file.openRecent"
                | "file.import"
                | "edit.pasteDesignLayers"
                | "edit.pasteCss"
        ) {
            return None;
        }
        let warnings = result.get("warnings").and_then(Value::as_array)?;
        // A paste is reported when something was left out or changed, as an import into the page.
        let pasted = matches!(command, "edit.pasteDesignLayers" | "edit.pasteCss");
        if pasted && warnings.is_empty() {
            return None;
        }
        let file_name = params
            .get("path")
            .and_then(Value::as_str)
            .and_then(|path| std::path::Path::new(path).file_name())
            .and_then(|name| name.to_str());
        if command != "file.import"
            && warnings.is_empty()
            && file_name.is_some_and(|name| name.to_ascii_lowercase().ends_with(".svg"))
        {
            return None;
        }
        // `file.import` of an SVG places a frame on the current page (no `pages`): its notes
        // are reported, but no pages were appended.
        let appended = command == "file.import" && result.get("pages").is_some();
        if command == "file.import" && !appended && warnings.is_empty() {
            return None;
        }
        let summary = result.get("summary");
        let count = |key: &str| summary.and_then(|s| s.get(key)).and_then(Value::as_u64);
        let name = summary
            .and_then(|s| s.get("name"))
            .and_then(Value::as_str)
            .or(file_name)
            .or_else(|| params.get("name").and_then(Value::as_str))
            .unwrap_or(if pasted {
                tr("Pasted design layers")
            } else {
                tr("Imported document")
            });
        let mut report = Self {
            name: name.chars().take(MAX_NAME_CHARS).collect(),
            pages: count("pages"),
            layers: count("layers"),
            images: count("images"),
            appended,
            placed: (command == "file.import" && !appended) || pasted,
            exported: false,
            uid: 0,
            notes: Vec::new(),
            shown: Vec::new(),
            note_count: 0,
        };
        report.add_notes(warnings);
        Some(report)
    }

    /// What an export of the file `name` left out or changed (its result's
    /// `warnings`); `None` when it left nothing out.
    pub fn from_export(name: &str, result: &Value) -> Option<Self> {
        let warnings = result
            .get("warnings")
            .and_then(Value::as_array)
            .filter(|warnings| !warnings.is_empty())?;
        let mut report = Self {
            name: name.chars().take(MAX_NAME_CHARS).collect(),
            pages: None,
            layers: None,
            images: None,
            appended: false,
            placed: false,
            exported: true,
            uid: 0,
            notes: Vec::new(),
            shown: Vec::new(),
            note_count: 0,
        };
        report.add_notes(warnings);
        // The writers' notes are lower-case fragments in English, shown as sentences.
        report.shown = report.shown.iter().map(|note| sentence(note)).collect();
        Some(report)
    }

    fn add_notes(&mut self, warnings: &[Value]) {
        for note in warnings.iter().filter_map(Value::as_str) {
            self.add_note(note);
        }
    }

    fn add_note(&mut self, note: &str) {
        self.note_count = self.note_count.saturating_add(1);
        if self.notes.len() < MAX_NOTES {
            let mut text: String = note.chars().take(MAX_NOTE_CHARS).collect();
            if note.chars().nth(MAX_NOTE_CHARS).is_some() {
                text.push('…');
            }
            self.shown.push(note_text(&text));
            self.notes.push(text);
        }
    }

    /// The report as the control channel and tests read it.
    pub fn inspect(&self) -> Value {
        json!({"name": self.name, "pages": self.pages, "layers": self.layers, "images": self.images,
            "appended": self.appended, "placed": self.placed, "exported": self.exported, "warnings": self.notes, "warningCount": self.note_count})
    }
}

/// `note` in the UI language when the catalog has it (the importers' fixed
/// notes: `.fig` imports name "the file" where REST imports name the JSON they
/// read); a repeat count (` (×N)`) is kept. The stored notes are lower-case
/// fragments; a known note is shown as a sentence, so its first letter is
/// capitalised here. Other notes (SVG's, say) are shown as they are.
pub fn note_text(note: &str) -> String {
    let translated = |base: &str| try_tr(base).map_or_else(|| base.to_owned(), sentence);
    match note.rsplit_once(" (×") {
        Some((base, count))
            if count
                .strip_suffix(')')
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) =>
        {
            format!("{} (×{count}", translated(base))
        }
        _ => translated(note),
    }
}

/// `text` with its first letter capitalised.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_command_makes_a_report() {
        let result = json!({"warnings": ["x"]});
        assert!(Report::from_result("object.resize", &json!({}), &result).is_none());
        assert!(Report::from_result("file.open", &json!({"path": "a.fig"}), &result).is_some());
    }

    #[test]
    fn a_result_without_warnings_makes_no_report() {
        assert!(Report::from_result("file.open", &json!({"path": "a.fig"}), &json!({})).is_none());
    }

    #[test]
    fn an_svg_opened_without_notes_has_nothing_to_report() {
        assert!(Report::from_result(
            "file.open",
            &json!({"path": "Logo.SVG"}),
            &json!({"warnings": []})
        )
        .is_none());
    }

    #[test]
    fn a_paste_is_reported_only_when_something_changed() {
        assert!(Report::from_result(
            "edit.pasteDesignLayers",
            &json!({}),
            &json!({"warnings": []})
        )
        .is_none());
        let report = Report::from_result(
            "edit.pasteCss",
            &json!({}),
            &json!({"warnings": ["gradient approximated"]}),
        )
        .expect("a report");
        assert!(report.placed, "a paste lands on the current page");
        assert_eq!(report.name, "Pasted design layers");
    }

    #[test]
    fn an_import_without_pages_or_notes_is_not_reported() {
        assert!(Report::from_result(
            "file.import",
            &json!({"path": "x.fig"}),
            &json!({"warnings": []})
        )
        .is_none());
    }

    #[test]
    fn a_report_reads_the_summary_and_the_warnings() {
        let result = json!({
            "pages": [1],
            "summary": {"name": "Brand.fig", "pages": 2, "layers": 10, "images": 1},
            "warnings": ["effect dropped", "font substituted"],
        });
        let report = Report::from_result("file.open", &json!({}), &result).expect("a report");
        assert_eq!(report.name, "Brand.fig");
        assert_eq!(
            (report.pages, report.layers, report.images),
            (Some(2), Some(10), Some(1))
        );
        assert_eq!(report.note_count, 2);
        assert_eq!(report.shown, vec!["effect dropped", "font substituted"]);
        assert!(!report.appended && !report.placed && !report.exported);
    }

    #[test]
    fn the_file_name_stands_in_for_a_summary_name() {
        let report = Report::from_result(
            "file.open",
            &json!({"path": "/tmp/Logo.fig"}),
            &json!({"warnings": []}),
        )
        .expect("a report");
        assert_eq!(report.name, "Logo.fig");
    }

    #[test]
    fn a_long_name_is_cut_to_five_hundred_and_twelve_characters() {
        let long = "a".repeat(1000);
        let report = Report::from_result(
            "file.open",
            &json!({"name": long}),
            &json!({"warnings": []}),
        )
        .expect("a report");
        assert_eq!(report.name.chars().count(), MAX_NAME_CHARS);
    }

    #[test]
    fn the_notes_are_capped_but_the_count_is_not() {
        let warnings: Vec<Value> = (0..MAX_NOTES + 1).map(|_| json!("kept")).collect();
        let report = Report::from_result("file.open", &json!({}), &json!({"warnings": warnings}))
            .expect("a report");
        assert_eq!(report.notes.len(), MAX_NOTES);
        assert_eq!(
            report.note_count,
            MAX_NOTES + 1,
            "the omitted one is counted"
        );
    }

    #[test]
    fn a_long_note_is_cut_and_marked() {
        let long = "b".repeat(MAX_NOTE_CHARS + 1);
        let report = Report::from_result("file.open", &json!({}), &json!({"warnings": [long]}))
            .expect("a report");
        let note = &report.notes[0];
        assert_eq!(
            note.chars().count(),
            MAX_NOTE_CHARS + 1,
            "the cap plus the ellipsis"
        );
        assert!(note.ends_with('…'));
        assert_eq!(
            Report::from_result(
                "file.open",
                &json!({}),
                &json!({"warnings": ["b".repeat(MAX_NOTE_CHARS)]})
            )
            .expect("a report")
            .notes[0]
                .chars()
                .count(),
            MAX_NOTE_CHARS,
            "an exact cap is not marked"
        );
    }

    #[test]
    fn an_export_is_reported_only_when_it_left_something_out() {
        assert!(Report::from_export("a.fig", &json!({"warnings": []})).is_none());
        assert!(Report::from_export("a.fig", &json!({})).is_none());
        let report = Report::from_export("a.fig", &json!({"warnings": ["links dropped"]}))
            .expect("a report");
        assert!(report.exported);
        assert_eq!(report.shown, vec!["Links dropped"]);
    }

    #[test]
    fn a_note_is_a_sentence_and_keeps_its_repeat_count() {
        assert_eq!(
            note_text("effect dropped"),
            "effect dropped",
            "English is the key: nothing to translate"
        );
        assert_eq!(note_text("effect dropped (×3)"), "effect dropped (×3)");
        assert_eq!(note_text("already Capital"), "already Capital");
        assert_eq!(note_text("odd (×)"), "odd (×)");
        assert_eq!(note_text("odd (×x)"), "odd (×x)");
    }

    #[test]
    fn the_inspection_carries_the_counts_and_the_notes() {
        let report = Report::from_export("a.fig", &json!({"warnings": ["links dropped"]}))
            .expect("a report");
        let inspected = report.inspect();
        assert_eq!(inspected["name"], "a.fig");
        assert_eq!(inspected["exported"], true);
        assert_eq!(inspected["warnings"], json!(["links dropped"]));
        assert_eq!(inspected["warningCount"], 1);
        assert_eq!(inspected["pages"], Value::Null);
    }
}
