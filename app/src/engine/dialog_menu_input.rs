//! Values collected by a menu or Actions command before dispatching it to the engine.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/menu_input.rs`. The model is the
//! reference's: what a command asks for, the Simplify tolerance curve, and the
//! pages and frames its lists offer. The window is a GPUI element and every
//! command leaves through the host's engine.

use figcraft_doc::{Document, NodeId};

/// Values collected by a menu or Actions command before dispatching it to the engine.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuInput {
    Link(String),
    Offset(f64),
    /// How much Simplify vector simplifies, 0 (least) to 100 (most); see [`simplify_tolerance`].
    Simplify(f64),
    MoveToPage,
    /// The frame Motion keys the selected frame's layers towards (`motion.fromStates`).
    MotionFromStates,
}

impl MenuInput {
    /// The engine command the value is for.
    pub fn command(&self) -> &'static str {
        match self {
            Self::Link(_) => "text.link",
            Self::Offset(_) => "vector.offset",
            Self::Simplify(_) => "vector.simplify",
            Self::MoveToPage => "object.moveToPage",
            Self::MotionFromStates => "motion.fromStates",
        }
    }

    /// The window's title: the command's own name.
    pub fn title(&self) -> &'static str {
        match self {
            Self::Link(_) => "Create link",
            Self::Offset(_) => "Offset path",
            Self::Simplify(_) => "Simplify vector",
            Self::MoveToPage => "Move to page",
            Self::MotionFromStates => "Keyframes from two states",
        }
    }
}

/// The selected frame `motion.fromStates` keys from: the one selected layer,
/// when it is a top-level frame.
pub fn state_frame(doc: &Document, selection: &[NodeId]) -> Option<NodeId> {
    match selection {
        [id] if doc.top_level_frame(*id) == Some(*id) => Some(*id),
        _ => None,
    }
}

/// The amount Simplify vector opens with: the tolerance the command uses when
/// given none.
pub const SIMPLIFY_DEFAULT: f64 = 50.0;

/// The `vector.simplify` tolerance for a Simplify amount from 0 to 100: 0.05 at
/// the least, 0.5 at the default 50 and 5 at the most, each step scaling it by
/// the same factor so the low end stays fine-grained. An amount out of range is
/// clamped; one that isn't a number reads as the default.
pub fn simplify_tolerance(amount: f64) -> f64 {
    let amount = if amount.is_finite() {
        amount.clamp(0.0, 100.0)
    } else {
        SIMPLIFY_DEFAULT
    };
    0.05 * 10f64.powf(amount / 50.0)
}

/// The pages Move to page offers: every page but the current one, and no
/// dividers, with the names the list shows.
pub fn pages_to_move(doc: &Document, page: NodeId) -> Vec<(NodeId, String)> {
    doc.pages
        .iter()
        .copied()
        .filter(|candidate| *candidate != page && !doc.is_divider(*candidate))
        .filter_map(|candidate| {
            doc.node(candidate)
                .map(|node| (candidate, node.name.clone()))
        })
        .collect()
}

/// The frames Motion keys towards: the page's top-level frames except the one
/// selected, with the names the list shows.
pub fn frames_to_animate(doc: &Document, page: NodeId, from: NodeId) -> Vec<(NodeId, String)> {
    doc.top_frames(page)
        .into_iter()
        .filter(|frame| *frame != from)
        .filter_map(|frame| doc.node(frame).map(|node| (frame, node.name.clone())))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;

    fn doc_with_frames() -> (Document, NodeId, [NodeId; 2]) {
        let mut doc = Document::new("menu input");
        let page = doc.pages[0];
        let first = doc
            .create(page, NodeKind::Frame, "First", 0.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        let second = doc
            .create(page, NodeKind::Frame, "Second", 120.0, 0.0, 100.0, 100.0)
            .expect("a frame");
        (doc, page, [first, second])
    }

    #[test]
    fn the_simplify_curve_is_anchored_at_the_references_points() {
        assert!((simplify_tolerance(0.0) - 0.05).abs() < 1e-9);
        assert!((simplify_tolerance(SIMPLIFY_DEFAULT) - 0.5).abs() < 1e-9);
        assert!((simplify_tolerance(100.0) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn every_simplify_step_scales_by_the_same_factor() {
        let one = simplify_tolerance(51.0) / simplify_tolerance(50.0);
        let other = simplify_tolerance(80.0) / simplify_tolerance(79.0);
        assert!((one - other).abs() < 1e-9, "{one} vs {other}");
        assert!(one > 1.0, "more simplification is a larger tolerance");
    }

    #[test]
    fn a_simplify_amount_out_of_range_is_clamped_and_a_non_number_is_the_default() {
        assert_eq!(simplify_tolerance(-10.0), simplify_tolerance(0.0));
        assert_eq!(simplify_tolerance(1000.0), simplify_tolerance(100.0));
        assert_eq!(
            simplify_tolerance(f64::NAN),
            simplify_tolerance(SIMPLIFY_DEFAULT)
        );
        assert_eq!(
            simplify_tolerance(f64::INFINITY),
            simplify_tolerance(SIMPLIFY_DEFAULT)
        );
    }

    #[test]
    fn the_state_frame_is_the_one_selected_top_level_frame() {
        let (doc, _page, [first, _second]) = doc_with_frames();
        assert_eq!(state_frame(&doc, &[first]), Some(first));
        assert_eq!(state_frame(&doc, &[]), None, "nothing selected");
        assert_eq!(state_frame(&doc, &[first, first]), None, "two selected");
        let page = doc.pages[0];
        assert_eq!(state_frame(&doc, &[page]), None, "a page is not a frame");
    }

    #[test]
    fn move_to_page_lists_the_other_pages() {
        let (mut doc, page, _frames) = doc_with_frames();
        let other = doc.add_page("Page 2");
        let pages = pages_to_move(&doc, page);
        assert_eq!(
            pages,
            vec![(other, "Page 2".to_owned())],
            "the current page is not a choice"
        );
        assert!(pages_to_move(&doc, other).iter().any(|(id, _)| *id == page));
    }

    #[test]
    fn motion_lists_the_other_frames_of_the_page() {
        let (doc, page, [first, second]) = doc_with_frames();
        assert_eq!(
            frames_to_animate(&doc, page, first),
            vec![(second, "Second".to_owned())]
        );
        assert!(frames_to_animate(&doc, page, second)
            .iter()
            .any(|(id, _)| *id == first));
    }

    #[test]
    fn a_command_names_itself() {
        assert_eq!(MenuInput::Link(String::new()).command(), "text.link");
        assert_eq!(MenuInput::MoveToPage.title(), "Move to page");
        assert_eq!(
            MenuInput::Simplify(SIMPLIFY_DEFAULT).command(),
            "vector.simplify"
        );
        assert_eq!(
            MenuInput::MotionFromStates.title(),
            "Keyframes from two states"
        );
    }
}
