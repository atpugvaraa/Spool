//! Files dropped on the home screen or the canvas open a frame later, behind a card that says what
//! is happening: opening a large `.fig` blocks the UI thread for a while, and the card is on
//! screen before it does (rather than a window that freezes without a word).
//!
//! Ported from figcraft's `ui-egui/src/pending_open.rs`. The queue and its words are here; the
//! card is a GPUI element, and the read future and the opened callback belong to the shell.

use figcraft_doc::NodeId;
use serde_json::Value;

use super::i18n::{trf, trn};

/// A dropped file waiting to be opened (`file.open`, a document of its own) or imported
/// (`file.import`, into the current document).
#[derive(Clone, Debug)]
pub struct PendingOpen {
    /// What the card shows for it (the file name).
    pub label: String,
    pub params: Value,
    pub command: &'static str,
    /// Canvas imports stay with the document and page that received the drop.
    pub target: Option<ImportTarget>,
}

/// The document and page a canvas import goes into.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportTarget {
    pub uid: u64,
    pub page: NodeId,
    pub name: String,
}

/// Space between files dropped together on the canvas.
pub const IMPORT_GAP: f64 = 20.0;

/// Frames the card is drawn before the files open: the first frame lays it out invisibly, so the
/// second is the first the window shows.
pub const FRAMES_BEFORE_OPENING: u8 = 2;

impl PendingOpen {
    /// Whether it goes into a document rather than opening one.
    pub fn is_import(&self) -> bool {
        self.command == "file.import"
    }

    /// Whether it lands on the canvas: an import with a position.
    pub fn on_canvas(&self) -> bool {
        self.is_import() && self.params.get("x").is_some()
    }
}

/// The card's title for `pending`, with the current document's name `doc_name` for an import
/// that names no target.
pub fn title(pending: &[PendingOpen], doc_name: &str) -> String {
    match pending.first().map(|pending| pending.command) {
        Some("file.import" | "image.replace" | "motion.audio") => {
            let name = pending
                .first()
                .and_then(|pending| pending.target.as_ref().map(|target| target.name.clone()))
                .unwrap_or_else(|| doc_name.to_owned());
            trf("Adding to {name}", &[("name", &name)])
        }
        _ => trn("Opening {n} files as new files", pending.len(), &[]),
    }
}

/// Where the next canvas import of a group starts: `right` (the previous one's right edge) plus
/// the gap.
pub fn beside(right: Option<f64>) -> Option<f64> {
    right.map(|right| right + IMPORT_GAP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn target() -> ImportTarget {
        ImportTarget {
            uid: 7,
            page: NodeId(3),
            name: "Board.fig".to_owned(),
        }
    }

    fn import(target: Option<ImportTarget>) -> PendingOpen {
        PendingOpen {
            label: "logo.svg".to_owned(),
            params: json!({"x": 10.0}),
            command: "file.import",
            target,
        }
    }

    #[test]
    fn an_import_names_its_target_or_the_current_document() {
        assert_eq!(
            title(&[import(Some(target()))], "Other.fig"),
            "Adding to Board.fig"
        );
        assert_eq!(title(&[import(None)], "Other.fig"), "Adding to Other.fig");
    }

    #[test]
    fn an_open_names_how_many_files() {
        let open = |command| PendingOpen {
            label: "a.fig".to_owned(),
            params: json!({}),
            command,
            target: None,
        };
        let titled = title(&[open("file.open"), open("file.open")], "x");
        assert!(titled.contains('2'), "{titled}: the count is in it");
    }

    #[test]
    fn a_canvas_import_is_an_import_with_a_position() {
        assert!(import(None).on_canvas());
        let mut placed = import(None);
        placed.params = json!({});
        assert!(placed.is_import() && !placed.on_canvas());
        let open = PendingOpen {
            label: "a.fig".to_owned(),
            params: json!({"x": 1.0}),
            command: "file.open",
            target: None,
        };
        assert!(!open.on_canvas(), "an open is not an import");
    }

    #[test]
    fn the_next_drop_starts_after_the_previous_one() {
        assert_eq!(beside(None), None);
        assert_eq!(beside(Some(100.0)), Some(100.0 + IMPORT_GAP));
    }
}
