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

/// The files waiting to open, and how many frames the card has shown.
///
/// The reference keeps these as `app.ui.pending_opens` and `pending_open_frames`; the
/// shell owns this instead, and drains it once the card has been on screen.
#[derive(Debug, Default)]
pub struct PendingOpens {
    items: Vec<PendingOpen>,
    frames: u8,
}

impl PendingOpens {
    /// Queue `pending` behind the ones already waiting.
    pub fn push(&mut self, pending: PendingOpen) {
        self.items.push(pending);
    }

    /// Whether nothing waits.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// How many files wait.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// The card's title, with the current document's name `doc_name`.
    pub fn title(&self, doc_name: &str) -> String {
        title(&self.items, doc_name)
    }

    /// Whether the card has been shown long enough to open the files: the
    /// reference waits [`FRAMES_BEFORE_OPENING`] frames (and for the contents
    /// to be read, which the shell adds).
    pub fn ready(&mut self) -> bool {
        if self.items.is_empty() {
            self.frames = 0;
            return false;
        }
        if self.frames >= FRAMES_BEFORE_OPENING {
            self.frames = 0;
            true
        } else {
            self.frames = self.frames.saturating_add(1);
            false
        }
    }

    /// Take the waiting files, in order.
    pub fn take(&mut self) -> std::vec::IntoIter<PendingOpen> {
        std::mem::take(&mut self.items).into_iter()
    }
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

    #[test]
    fn the_card_shows_two_frames_before_the_files_open() {
        let mut queue = PendingOpens::default();
        assert!(!queue.ready(), "nothing waits");
        queue.push(import(None));
        assert!(!queue.ready(), "the first frame lays it out");
        assert!(!queue.ready(), "the second shows it");
        assert!(queue.ready(), "then the files open");
        assert!(!queue.ready(), "and the wait starts over");
    }

    #[test]
    fn an_empty_queue_resets_the_wait() {
        let mut queue = PendingOpens::default();
        queue.push(import(None));
        assert!(!queue.ready());
        let _ = queue.take();
        assert!(!queue.ready());
        queue.push(import(None));
        assert!(!queue.ready(), "the count restarted");
    }

    #[test]
    fn the_queue_keeps_the_order_and_counts_them() {
        let mut queue = PendingOpens::default();
        queue.push(import(None));
        queue.push(PendingOpen {
            label: "b".to_owned(),
            ..import(None)
        });
        assert_eq!(queue.len(), 2);
        assert!(!queue.is_empty());
        assert_eq!(queue.title("Other.fig"), "Adding to Other.fig");
        let labels: Vec<String> = queue.take().map(|pending| pending.label).collect();
        assert_eq!(labels, ["logo.svg", "b"]);
        assert!(queue.is_empty());
    }
}
