//! Branches in the UI: the banner on a branch tab ("Branch of <file>", Review and merge) and the
//! review dialog: the main file and the branch side by side (or one over the other) with Dev
//! Mode's compare pieces, the conflicts with a branch / main choice each, what changed on each
//! side, and Update from main / Merge. The Branches list is in the version history panel.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/branch_ui.rs`. The model is the reference's: the
//! open review's state, the cache of what it worked out from, and the frame lookup the images
//! use. The window is a GPUI element.

use std::collections::BTreeMap;
use std::sync::Arc;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::branches::{Review, Side};
use serde_json::{json, Value};

use super::panel_dev_compare::{Mode, Shot};

/// The open review dialog.
pub struct ReviewView {
    /// The main file's tab (its uid) and the branch.
    pub main: u64,
    pub id: String,
    pub mode: Mode,
    /// Where the overlay slider is (0 = all branch, 1 = all main).
    pub split: f32,
    /// The side chosen per conflict key.
    pub picks: BTreeMap<String, Side>,
    /// The layer whose frame the images show.
    selected: Option<NodeId>,
    hovered: Option<NodeId>,
    cache: Option<Cached>,
}

impl ReviewView {
    /// A review of branch `id` of the main file `main`, with nothing chosen yet.
    pub fn new(main: u64, id: String) -> Self {
        Self {
            main,
            id,
            mode: Mode::default(),
            split: 0.5,
            picks: BTreeMap::new(),
            selected: None,
            hovered: None,
            cache: None,
        }
    }

    /// The side chosen per conflict key, as `branch.updateFromMain` and
    /// `branch.merge` read it.
    pub fn resolutions(&self) -> Value {
        json!(self
            .picks
            .iter()
            .map(|(key, side)| (key.clone(), json!(side.name())))
            .collect::<serde_json::Map<_, _>>())
    }
}

/// What the dialog shows, built for one version of the main file and the branch.
struct Cached {
    /// The base, branch and main file it was built for (when one changes, it is built again).
    docs: [Arc<Document>; 3],
    /// The branch and the main file the review was worked out from, which the shots show: a
    /// branch made outside a live session shows what it adds under the ids merging gives it.
    shown: Option<(Arc<Document>, Arc<Document>)>,
    review: Result<Review, String>,
    /// The frame the shots show, and the main file's and the branch's renderings of it.
    shots: Option<(NodeId, Option<Shot>, Option<Shot>)>,
}

/// The top-level frame (a page's child) `id` is in, or `id` itself.
pub fn frame_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut cur = id;
    for _ in 0..10_000 {
        let parent = doc.node(cur)?.parent?;
        if doc.node(parent)?.is_page() {
            return Some(cur);
        }
        cur = parent;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;

    #[test]
    fn a_layer_belongs_to_its_top_level_frame() {
        let mut doc = Document::new("branch");
        let page = doc.pages[0];
        let frame = doc
            .create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        let group = doc
            .create(frame, NodeKind::Group, "Group", 10.0, 10.0, 50.0, 50.0)
            .expect("a group");
        let layer = doc
            .create(group, NodeKind::Rectangle, "Rect", 20.0, 20.0, 10.0, 10.0)
            .expect("a layer");
        assert_eq!(frame_of(&doc, layer), Some(frame), "through the group");
        assert_eq!(frame_of(&doc, group), Some(frame));
        assert_eq!(frame_of(&doc, frame), Some(frame), "a frame is its own");
        assert_eq!(frame_of(&doc, page), None, "a page has no frame above it");
    }

    #[test]
    fn a_missing_node_has_no_frame() {
        let doc = Document::new("branch");
        assert_eq!(frame_of(&doc, NodeId(9999)), None);
    }

    #[test]
    fn the_picks_are_the_resolutions_the_commands_read() {
        let mut view = ReviewView::new(7, "b1".to_owned());
        assert_eq!(view.resolutions(), json!({}));
        view.picks.insert("k1".to_owned(), Side::Branch);
        view.picks.insert("k2".to_owned(), Side::Main);
        assert_eq!(view.resolutions(), json!({"k1": "branch", "k2": "main"}));
    }
}
