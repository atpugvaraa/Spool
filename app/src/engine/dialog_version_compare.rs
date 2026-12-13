//! Comparing two versions of the file (`version.compare`): two saved versions, or a saved
//! version and the current file, with Dev Mode's compare pieces. The frame of the chosen (or
//! first) changed layer is shown in both versions, side by side or one over the other with a
//! slider, its changed layers outlined, next to the list of every changed layer and its property
//! changes. The two versions are picked at the bottom. Nothing is edited. Opened from a version's
//! menu in the version history panel.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/version_compare.rs`. The model is the
//! reference's: the open view, what it compared and the page or frame its images show. The
//! window is a GPUI element.

use std::sync::Arc;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::devcompare::Comparison;
use serde_json::Value;

use super::dialog_branch::frame_of;
use super::i18n::{tr, trn};
use super::panel_dev_compare::{Mode, Shot};

/// The open compare window. A side is a saved version's id, or `None` for the current file.
pub struct CompareView {
    pub from: Option<String>,
    pub to: Option<String>,
    pub mode: Mode,
    /// Where the overlay slider is (0 = all `to`, 1 = all `from`).
    pub split: f32,
    /// The layer whose frame the images show.
    selected: Option<NodeId>,
    hovered: Option<NodeId>,
    cache: Option<Cached>,
}

impl CompareView {
    /// A comparison of `from` against `to`, both `None` for the current file.
    pub fn new(from: Option<String>, to: Option<String>) -> Self {
        Self {
            from,
            to,
            mode: Mode::default(),
            split: 0.5,
            selected: None,
            hovered: None,
            cache: None,
        }
    }

    /// The view `version.compare {show}` (or `ui.set`) asks for: `data` holds the `from` and
    /// `to` version ids (null: the current file).
    pub fn requested(data: &Value) -> Self {
        let side = |key: &str| {
            data.get(key)
                .and_then(Value::as_str)
                .filter(|side| *side != "current")
                .map(str::to_string)
        };
        Self::new(side("from"), side("to"))
    }
}

/// What the window shows, built for one pair of versions (and one state of the current file).
struct Cached {
    from: Option<String>,
    to: Option<String>,
    /// The two documents compared; `None` when a version can't be read.
    docs: Option<[Arc<Document>; 2]>,
    cmp: Option<Comparison>,
    /// The frame the shots show, and its renderings in the `from` and `to` documents.
    shots: Option<(NodeId, Option<Shot>, Option<Shot>)>,
}

/// A saved version as the pickers list it: (id, name, when).
pub type VersionRow = (String, String, u64);

/// What the window asks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Show this layer's frame.
    Show(NodeId),
    /// Compare this version on the `from` side (`None`: the current file).
    From(Option<String>),
    /// Compare this version on the `to` side.
    To(Option<String>),
    /// Close the window.
    Close,
}

/// What the images show for changed layer `id`: the whole page when it is a page, else the
/// top-level layer it is in (in the newer document `b`, or else the older `a`).
pub fn subject(a: &Document, b: &Document, id: NodeId) -> Option<NodeId> {
    if [a, b]
        .iter()
        .any(|doc| doc.node(id).is_some_and(figcraft_doc::Node::is_page))
    {
        return Some(id);
    }
    frame_of(b, id).or_else(|| frame_of(a, id))
}

/// Layer `id` is in `subject` (and isn't it).
pub fn inside(doc: &Document, id: NodeId, subject: NodeId) -> bool {
    let mut cur = id;
    for _ in 0..10_000 {
        match doc.node(cur).and_then(|node| node.parent) {
            Some(parent) if parent == subject => return true,
            Some(parent) => cur = parent,
            None => return false,
        }
    }
    false
}

/// How many layers changed, and how.
pub fn summary(cmp: &Comparison) -> String {
    if cmp.changes.is_empty() {
        return tr("No changes").to_owned();
    }
    let parts: Vec<String> = [
        (cmp.modified, "{n} changed"),
        (cmp.added, "{n} added"),
        (cmp.removed, "{n} removed"),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, key)| trn(key, *n, &[]))
    .collect();
    trn(
        "{n} layers · {parts}",
        cmp.changes.len(),
        &[("parts", &parts.join(", "))],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;
    use serde_json::json;

    fn doc_with_frame() -> (Document, NodeId, NodeId) {
        let mut doc = Document::new("compare");
        let page = doc.pages[0];
        let frame = doc
            .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        let layer = doc
            .create(frame, NodeKind::Rectangle, "Rect", 10.0, 10.0, 10.0, 10.0)
            .expect("a layer");
        (doc, frame, layer)
    }

    #[test]
    fn a_request_reads_the_two_sides() {
        let view = CompareView::requested(&json!({"from": "v1", "to": "v2"}));
        assert_eq!(view.from.as_deref(), Some("v1"));
        assert_eq!(view.to.as_deref(), Some("v2"));
        let view = CompareView::requested(&json!({"from": "current", "to": null}));
        assert_eq!(view.from, None, "the current file is no version id");
        assert_eq!(view.to, None);
    }

    #[test]
    fn a_layer_shows_its_frame_and_a_page_shows_itself() {
        let (doc, frame, layer) = doc_with_frame();
        let other = Document::new("other");
        assert_eq!(subject(&doc, &other, layer), Some(frame), "found in `a`");
        assert_eq!(subject(&other, &doc, layer), Some(frame), "found in `b`");
        let page = doc.pages[0];
        assert_eq!(
            subject(&doc, &other, page),
            Some(page),
            "a page is its own subject"
        );
        assert_eq!(subject(&doc, &other, NodeId(9999)), None);
    }

    #[test]
    fn inside_walks_to_the_subject_but_not_through_it() {
        let (doc, frame, layer) = doc_with_frame();
        assert!(inside(&doc, layer, frame));
        assert!(!inside(&doc, frame, frame), "a frame is not inside itself");
        assert!(
            inside(&doc, layer, doc.pages[0]),
            "the page holds the frame"
        );
        assert!(!inside(&doc, NodeId(9999), frame));
    }

    #[test]
    fn no_changes_says_so() {
        let a = Document::new("a");
        let b = Document::new("b");
        assert_eq!(
            summary(&figcraft_engine::devcompare::compare_docs(&a, &b)),
            "No changes"
        );
    }
}
