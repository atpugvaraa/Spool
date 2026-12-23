//! The import report: what a successful `.fig`, REST JSON or SVG import left out or changed, shown
//! in a dialog window after the file opens, so the notes don't vanish with a toast. An export that
//! left something out (`.fig`, `.jam`, a page file) is reported in the same window.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/import_report.rs`. The model is the reference's;
//! the window is a GPUI element. The higher-limits retry queue waits for Spool's pending-open
//! state.

use std::cell::RefCell;
use std::rc::Rc;

use gpui::{
    div, px, rgb, AnyElement, Context, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled,
};
use serde_json::{json, Value};

use super::i18n::{tr, trn, try_tr};
use super::pending_open::{ImportTarget, PendingOpen};
use crate::theme;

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

/// A higher-limits retry waiting for the viewer's answer.
#[derive(Clone, Debug)]
pub struct FigRetry {
    /// What would be opened again.
    pub pending: PendingOpen,
    /// Some layers of the first import were left out (else it did not open at all).
    pub partial: bool,
}

/// The retry to offer for a `command` that hit the import limit, or `None` when it is not one
/// to retry: another command, an already higher-limits request, or no source to name.
///
/// `target` is the document and page an import went into, when it went into one.
pub fn retry_for(
    command: &'static str,
    params: &Value,
    partial: bool,
    target: Option<ImportTarget>,
) -> Option<FigRetry> {
    if !matches!(command, "file.open" | "file.openRecent" | "file.import") {
        return None;
    }
    if params.get("higherFigLimits").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let source = params
        .get("path")
        .or_else(|| params.get("name"))
        .and_then(Value::as_str)?;
    let label = std::path::Path::new(source)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(source)
        .chars()
        .take(MAX_NAME_CHARS)
        .collect();
    let mut params = params.clone();
    let (command, target) = if command == "file.import" && !partial {
        (command, Some(target?))
    } else {
        // A new tab keeps the existing partial result, including any edits and appended pages.
        params = if params.get("path").is_some() {
            json!({"path": params["path"].take()})
        } else {
            json!({"name": params["name"].take(), "data": params["data"].take()})
        };
        ("file.open", None)
    };
    params["higherFigLimits"] = json!(true);
    Some(FigRetry {
        pending: PendingOpen {
            label,
            params,
            command,
            target,
        },
        partial,
    })
}

// ═══════════════════════════════════════════════════════════════════════════
// The window
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface hosting the import report window must be able to do.
pub trait ImportReportHost: Sized + 'static {
    /// Close the window.
    fn close_import_report(&mut self, cx: &mut Context<Self>);
}

/// The shared state a surface holds for the window: the report, or none.
///
/// A report goes with its document: the surface that holds it clears it when
/// the document it names closes.
pub type ImportReportHandle = Rc<RefCell<Option<Report>>>;

/// The window: what was left out or changed, the counts and the notes.
///
/// Draws nothing without a report.
pub fn import_report_dialog<T: ImportReportHost>(
    report: &ImportReportHandle,
    cx: &mut Context<T>,
) -> AnyElement {
    let Some(report) = report.borrow().clone() else {
        return div().into_any_element();
    };
    let title = if report.exported {
        "Export report"
    } else {
        "Import report"
    };
    let status = if report.exported {
        tr("Exported as a copy; this document is unchanged")
    } else if report.appended {
        tr("Pages added to the document")
    } else if report.placed {
        tr("Placed on the current page")
    } else {
        tr("Opened as a new document")
    };
    let counts: Vec<String> = [
        (tr("Pages"), report.pages),
        (tr("Layers"), report.layers),
        (tr("Images"), report.images),
    ]
    .into_iter()
    .filter_map(|(label, count)| count.map(|n| format!("{label}: {n}")))
    .collect();
    let omitted = report.note_count.saturating_sub(report.notes.len());

    let mut body = swiftui_rs::prelude::VStack::new()
        .spacing(8.0)
        .stretch()
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child(title),
        )
        .child(
            div()
                .text_xs()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child(report.name.clone()),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(status.to_owned()),
        );
    if !counts.is_empty() {
        body = body.child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(counts.join(" · ")),
        );
    }
    if report.notes.is_empty() {
        body = body.child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(tr("No compatibility warnings reported").to_owned()),
        );
    } else {
        let intro = if report.exported {
            tr("The exported file can't hold everything in this document yet. The notes list what was left out or changed in it; this document is unchanged.")
        } else {
            tr("Spool doesn't support every feature of these files yet. The notes list what was left out or changed in the imported copy; the original file is unchanged.")
        };
        let mut notes = div()
            .id("import-report-notes")
            .debug_selector(|| "import-report-notes".to_owned())
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(260.0))
            .overflow_y_scroll();
        for note in &report.shown {
            notes = notes.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .child(note.clone()),
            );
        }
        body = body
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::tokens_now().text))
                    .child(tr("Compatibility notes").to_owned()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(intro.to_owned()),
            )
            .child(notes);
    }
    if omitted > 0 {
        body = body.child(
            div()
                .id("import-report-omitted")
                .debug_selector(|| "import-report-omitted".to_owned())
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(trn("{n} more notes omitted from this report", omitted, &[])),
        );
    }

    div()
        .id("import-report-window")
        .debug_selector(|| "import-report-window".to_owned())
        .flex()
        .flex_col()
        .w(px(420.0))
        .gap(px(8.0))
        .p(px(14.0))
        .rounded_lg()
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .child(body)
        .child(
            div().flex().justify_end().child(
                div()
                    .id("import-report-close")
                    .debug_selector(|| "import-report-close".to_owned())
                    .h(px(22.0))
                    .px(px(8.0))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .bg(rgb(theme::tokens_now().selected_row))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .child(tr("Close").to_owned())
                    .on_click(cx.listener(|host, _, _window, cx| host.close_import_report(cx))),
            ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeId;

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

    // ── The window, in a real window ─────────────────────────────────────────

    use gpui::{point, size, Entity, Modifiers, Render, VisualTestContext, Window};

    /// A surface for the window to live on: it draws it and remembers the close.
    struct Host {
        report: ImportReportHandle,
        closed: Rc<RefCell<bool>>,
    }

    impl Host {
        fn new(report: Option<Report>) -> Self {
            Self {
                report: Rc::new(RefCell::new(report)),
                closed: Rc::new(RefCell::new(false)),
            }
        }
    }

    impl ImportReportHost for Host {
        fn close_import_report(&mut self, cx: &mut Context<Self>) {
            *self.closed.borrow_mut() = true;
            cx.notify();
        }
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            import_report_dialog(&self.report, cx)
        }
    }

    /// Draw the window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(500.0), px(500.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// Click an element the window draws.
    fn click(window: &mut VisualTestContext, selector: &'static str) {
        let bounds = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the window draws {selector}"));
        window.simulate_click(bounds.center(), Modifiers::none());
        window.run_until_parked();
    }

    #[gpui::test]
    fn the_window_draws_the_notes_and_closes(cx: &mut gpui::TestAppContext) {
        let report = Report::from_export("a.fig", &json!({"warnings": ["links dropped"]}))
            .expect("a report");
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host::new(Some(report)));
        draw(&root, window);
        assert!(
            window.debug_bounds("import-report-notes").is_some(),
            "the notes are listed"
        );
        click(window, "import-report-close");
        assert!(root.read_with(cx, |host, _| *host.closed.borrow()));
    }

    #[gpui::test]
    fn no_report_draws_nothing(cx: &mut gpui::TestAppContext) {
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host::new(None));
        draw(&root, window);
        assert!(window.debug_bounds("import-report-window").is_none());
    }

    // ── The retry ───────────────────────────────────────────────────────────

    fn target() -> ImportTarget {
        ImportTarget {
            uid: 7,
            page: NodeId(3),
            name: "Board.fig".to_owned(),
        }
    }

    #[test]
    fn only_a_file_command_is_retried() {
        assert!(retry_for("object.rename", &json!({"path": "a.fig"}), false, None).is_none());
        assert!(retry_for("file.open", &json!({"path": "a.fig"}), false, None).is_some());
    }

    #[test]
    fn an_already_higher_limits_request_is_not_retried() {
        assert!(retry_for(
            "file.open",
            &json!({"path": "a.fig", "higherFigLimits": true}),
            false,
            None
        )
        .is_none());
    }

    #[test]
    fn a_retry_needs_a_source() {
        assert!(retry_for("file.open", &json!({}), false, None).is_none());
    }

    #[test]
    fn an_import_that_opened_into_a_page_retries_into_it() {
        let retry = retry_for(
            "file.import",
            &json!({"path": "a.fig", "x": 1.0}),
            false,
            Some(target()),
        )
        .expect("a retry");
        assert_eq!(retry.pending.command, "file.import");
        assert_eq!(retry.pending.target, Some(target()));
        assert_eq!(retry.pending.params["higherFigLimits"], json!(true));
        assert_eq!(retry.pending.params["path"], "a.fig");
        assert!(!retry.partial);
    }

    #[test]
    fn an_import_without_a_target_is_not_retried() {
        assert!(
            retry_for("file.import", &json!({"path": "a.fig"}), false, None).is_none(),
            "there is nowhere to import it"
        );
    }

    #[test]
    fn a_partial_import_retries_as_a_new_tab_with_what_it_had() {
        let retry = retry_for(
            "file.import",
            &json!({"name": "a.fig", "data": "AAAA"}),
            true,
            Some(target()),
        )
        .expect("a retry");
        assert_eq!(retry.pending.command, "file.open");
        assert_eq!(
            retry.pending.target, None,
            "a new tab is not tied to the page"
        );
        assert_eq!(retry.pending.params["name"], "a.fig");
        assert_eq!(retry.pending.params["data"], "AAAA");
        assert!(retry.partial);
    }

    #[test]
    fn a_recent_file_retries_by_path() {
        let retry =
            retry_for("file.openRecent", &json!({"path": "a.fig"}), false, None).expect("a retry");
        assert_eq!(retry.pending.command, "file.open");
        assert_eq!(
            retry.pending.params,
            json!({"path": "a.fig", "higherFigLimits": true})
        );
    }
}
