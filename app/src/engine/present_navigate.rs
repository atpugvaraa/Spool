//! Present navigation: the screens a prototype flow reaches.
//!
//! Ported from figcraft's `ui-egui/src/present/navigate.rs`, the reachable-flow walk:
//! [`flow_frames`] lists the screens a flow from a start can reach, and
//! [`PresentPlayer::flow_frames`] adds the screen on show. The rest of that file is already in
//! [`super::present_player`] (`sync`, `relayout`, `go`, `restart`, `arrive`, `next_delay`) or
//! belongs to units not ported yet: overlays and their closing transitions, scrolling,
//! media, inspect/snapshot and the transition clock.

use std::collections::{HashMap, HashSet, VecDeque};

use figcraft_doc::proto::Action;
use figcraft_doc::{Document, NodeId};
use figcraft_engine::proto_run;

use super::present_player::PresentPlayer;

impl PresentPlayer {
    /// The frames of the flow playing: [`flow_frames`] from where it started, with the frame on
    /// screen (wherever it came from).
    pub fn flow_frames(&self) -> Vec<NodeId> {
        let mut out = self
            .doc()
            .map(|doc| flow_frames(doc, self.start))
            .unwrap_or_default();
        if !out.contains(&self.current) {
            out.push(self.current);
        }
        out
    }
}

/// The screens a flow from `start` can reach: `start`, then every frame a "Navigate to" leads to
/// from a screen already reached or from an overlay one opens (overlays themselves aren't screens),
/// in the order they are reached. A destination counts as the player shows it: a section as its
/// first frame, a layer inside a frame as that frame.
pub fn flow_frames(doc: &Document, start: NodeId) -> Vec<NodeId> {
    let no_visits = HashMap::new();
    let mut screens = vec![start];
    // What has been walked for its interactions (screens and overlays alike); a frame first opened
    // as an overlay still becomes a screen when a "Navigate to" leads there.
    let mut walked: HashSet<NodeId> = HashSet::from([start]);
    let mut queue: VecDeque<NodeId> = VecDeque::from([start]);
    while let Some(root) = queue.pop_front() {
        for id in doc.subtree(root) {
            let Some(node) = doc.node(id) else { continue };
            for interaction in &node.interactions {
                for action in figcraft_doc::proto::walk(&interaction.actions) {
                    let (dest, screen) = match action {
                        Action::Navigate { dest, .. } => {
                            let Some(top) = proto_run::navigate_target(doc, *dest, &no_visits)
                            else {
                                continue;
                            };
                            (top, true)
                        }
                        Action::OpenOverlay { dest, .. } | Action::SwapOverlay { dest } => {
                            (*dest, false)
                        }
                        _ => continue,
                    };
                    if !doc.contains(dest) {
                        continue;
                    }
                    if screen && !screens.contains(&dest) {
                        screens.push(dest);
                    }
                    if walked.insert(dest) {
                        queue.push_back(dest);
                    }
                }
            }
        }
    }
    screens
}

#[cfg(test)]
mod tests {
    use crate::engine::present_player::Motion;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use figcraft_doc::proto::{ConditionalBlock, Easing, Interaction, Transition, Trigger};
    use figcraft_doc::NodeKind;
    use figcraft_engine::Session;

    use super::*;

    /// A document with frames A, B and C on its first page.
    fn frames() -> (Document, NodeId, NodeId, NodeId) {
        let session = Session::new();
        let mut doc = Document::clone(&session.docs[session.active].doc);
        let page = doc.first_page().unwrap();
        let a = doc
            .create(page, NodeKind::Frame, "A", 0.0, 0.0, 100.0, 100.0)
            .unwrap();
        let b = doc
            .create(page, NodeKind::Frame, "B", 120.0, 0.0, 100.0, 100.0)
            .unwrap();
        let c = doc
            .create(page, NodeKind::Frame, "C", 240.0, 0.0, 100.0, 100.0)
            .unwrap();
        (doc, a, b, c)
    }

    fn navigate(dest: NodeId) -> Action {
        Action::Navigate {
            dest,
            preserve_scroll: false,
        }
    }

    fn interaction(actions: Vec<Action>) -> Interaction {
        Interaction {
            trigger: Trigger::OnClick,
            actions,
            transition: Transition::Instant,
            duration_ms: 0,
            easing: Easing::Linear,
            delay_ms: 0,
            bound: BTreeMap::new(),
        }
    }

    /// Give `from` one interaction running `action`.
    fn link(doc: &mut Document, from: NodeId, action: Action) {
        doc.node_mut(from)
            .unwrap()
            .interactions
            .push(interaction(vec![action]));
    }

    #[test]
    fn a_linear_flow_lists_its_screens_in_order() {
        let (mut doc, a, b, c) = frames();
        link(&mut doc, a, navigate(b));
        link(&mut doc, b, navigate(c));
        assert_eq!(flow_frames(&doc, a), [a, b, c]);
        assert_eq!(flow_frames(&doc, b), [b, c], "a flow starts where asked");
    }

    #[test]
    fn unreachable_screens_are_not_in_the_flow() {
        let (mut doc, a, b, c) = frames();
        link(&mut doc, a, navigate(b));
        assert_eq!(flow_frames(&doc, a), [a, b]);
        assert!(!flow_frames(&doc, a).contains(&c));
    }

    #[test]
    fn a_loop_lists_each_screen_once() {
        let (mut doc, a, b, _c) = frames();
        link(&mut doc, a, navigate(b));
        link(&mut doc, b, navigate(a));
        assert_eq!(flow_frames(&doc, a), [a, b]);
    }

    #[test]
    fn an_overlay_is_walked_but_is_not_a_screen() {
        let (mut doc, a, b, _c) = frames();
        let page = doc.page_of(a).unwrap();
        let overlay = doc
            .create(page, NodeKind::Frame, "O", 0.0, 200.0, 100.0, 100.0)
            .unwrap();
        link(&mut doc, a, Action::SwapOverlay { dest: overlay });
        link(&mut doc, overlay, navigate(b));
        assert_eq!(
            flow_frames(&doc, a),
            [a, b],
            "the overlay leads on but is not a screen"
        );
    }

    #[test]
    fn a_section_destination_is_the_frame_it_shows_first() {
        let (mut doc, a, _b, c) = frames();
        let page = doc.page_of(a).unwrap();
        let section = doc
            .create(
                page,
                NodeKind::Section {
                    contents_hidden: false,
                },
                "S",
                400.0,
                0.0,
                300.0,
                300.0,
            )
            .unwrap();
        let first = doc
            .create(section, NodeKind::Frame, "First", 0.0, 0.0, 100.0, 100.0)
            .unwrap();
        let second = doc
            .create(section, NodeKind::Frame, "Second", 120.0, 0.0, 100.0, 100.0)
            .unwrap();
        link(&mut doc, c, navigate(section));
        assert_eq!(flow_frames(&doc, c), [c, first]);
        assert!(!flow_frames(&doc, c).contains(&second));
    }

    #[test]
    fn a_navigate_inside_a_conditional_counts() {
        let (mut doc, a, b, _c) = frames();
        link(
            &mut doc,
            a,
            Action::Conditional {
                blocks: vec![ConditionalBlock {
                    condition: None,
                    actions: vec![navigate(b)],
                }],
            },
        );
        assert_eq!(flow_frames(&doc, a), [a, b]);
    }

    #[test]
    fn the_players_flow_includes_the_screen_it_is_on() {
        let (mut doc, a, b, c) = frames();
        link(&mut doc, a, navigate(b));
        let doc = Arc::new(doc);
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        assert_eq!(player.flow_frames(), [a, b]);
        player.step(a, &navigate(c), Motion::CUT, 1.0);
        assert_eq!(player.current, c);
        assert_eq!(
            player.flow_frames(),
            [a, b, c],
            "the screen on show is listed even when the flow does not reach it"
        );
    }
}
