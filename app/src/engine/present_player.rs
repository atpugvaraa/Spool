//! Present player: the prototype running full-window, frame to frame.
//!
//! Ported from figcraft's `ui-egui/src/present/player.rs` and `present/navigate.rs`, model
//! only: this unit owns what the player knows, not what it draws. It keeps the screen it is
//! on, the screens it came from, which frame each section showed last, which after-delay
//! interactions already fired, the variables prototype actions set, and the transition clock.
//!
//! What runs here:
//!
//! - [`PresentPlayer::sync`] follows the editor's document into the player's own copy, and
//!   [`PresentPlayer::relayout`] plays interactive-component interactions on that copy
//!   (`proto_run::play_interactions`).
//! - [`PresentPlayer::step`] runs the model actions: Navigate (through
//!   `proto_run::navigate_target`, so a section goes to the frame it showed last), Back,
//!   Conditional (the first block whose condition holds, through `proto_run::branch`),
//!   SetVariable (`proto_run::set_variable`) and SetVariableMode
//!   (`proto_run::set_mode_by_id`).
//! - [`PresentPlayer::key`] runs the key-press interactions of the screen.
//! - [`PresentPlayer::next_delay`] / [`PresentPlayer::fire_due`] run after-delay timers,
//!   each once per arrival.
//! - [`PresentPlayer::advance`] ends a finished transition.
//!
//! Declared, not ported in this unit: overlays and their opening/closing transitions,
//! scrolling and scroll animations, video and audio media, widget fields and widget events,
//! mouse/pointer input, and every pixel the model will be drawn with. [`PresentPlayer::hotspots`]
//! is the one geometry query included, because the screen's hotspots are model data; it
//! reuses `proto_run::hotspots`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use figcraft_doc::proto::{
    Action, ConditionalBlock, Easing, Interaction, OverlayAnchor, OverlayPosition, Transition,
    Trigger, VideoOp,
};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::proto_run;
use figcraft_geom::Rect;

/// One screen the player came from, for [`PresentPlayer::back`].
///
/// The transition that led away from it is not kept yet: the transition unit adds the
/// timing it needs to play the way back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Visit {
    /// The frame that was on screen.
    pub frame: NodeId,
}

/// A transition in flight.
///
/// The model only keeps its clock; drawing the two screens is the transition unit's job.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anim {
    /// The frame the transition left.
    pub from: NodeId,
    /// When it started, in seconds.
    pub started: f64,
    /// How long it runs, in seconds (always above zero: instant changes keep no animation).
    pub duration: f64,
}

/// What the player shows around the prototype.
///
/// Only the flags the model reads live here; the drawing unit extends it with scale,
/// device frame, comments and the rest.
#[derive(Clone, Debug)]
pub struct View {
    /// Whether [`PresentPlayer::hotspots`] returns the screen's hotspots.
    pub hotspot_hints: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            hotspot_hints: true,
        }
    }
}

/// What running an action changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Step {
    /// Nothing ran, or what ran changed nothing visible.
    #[default]
    None,
    /// Variables or a variable mode changed, and the document was laid out again.
    Variables,
    /// The screen changed (a navigation or a back).
    Screen,
}

impl Step {
    /// The furthest-reaching of two steps: a screen change hides a variable change.
    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (Self::Screen, _) | (_, Self::Screen) => Self::Screen,
            (Self::Variables, _) | (_, Self::Variables) => Self::Variables,
            _ => Self::None,
        }
    }
}

/// The transition an interaction plays: its kind, length in seconds and easing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub transition: Transition,
    pub dur: f64,
    pub easing: Easing,
}

impl Motion {
    /// No transition: an instant cut.
    pub const CUT: Motion = Motion {
        transition: Transition::Instant,
        dur: 0.0,
        easing: Easing::Linear,
    };
}

/// An overlay action an interaction asked for, for the presenter to run (the player has no
/// overlay state).
#[derive(Clone, Debug, PartialEq)]
pub enum OverlayAction {
    /// Open `dest` over the screen, hanging off `node`.
    Open {
        node: NodeId,
        dest: NodeId,
        position: OverlayPosition,
        close_on_outside: bool,
        background: Option<figcraft_doc::color::Color>,
        offset: Option<[f64; 2]>,
        anchor: OverlayAnchor,
        motion: Motion,
    },
    /// Swap the top overlay's layer for `dest`.
    Swap {
        node: NodeId,
        dest: NodeId,
        motion: Motion,
    },
    /// Close the top overlay.
    Close,
}

/// The prototype player's model: where it is, where it came from, and what it has run.
pub struct PresentPlayer {
    /// The frame the flow started on (or the last one picked).
    pub start: NodeId,
    /// The frame on screen.
    pub current: NodeId,
    /// The screens left behind, the last one last: Back pops one.
    pub history: Vec<Visit>,
    /// Which frame each section showed last (`proto_run::remember_sections`).
    pub sections: HashMap<NodeId, NodeId>,
    /// When the screen on show arrived, in seconds: after-delay timers start here.
    pub arrived: f64,
    /// The after-delay interactions that already fired on this screen, as (layer, index).
    pub delays_fired: HashSet<(NodeId, usize)>,
    /// Video actions interactions asked for, for the presenter to run on its media
    /// (the player has no media state of its own).
    pub videos: Vec<(NodeId, VideoOp, f64)>,
    /// Overlay actions interactions asked for, for the presenter to run (the player has no
    /// overlay state of its own).
    pub overlays: Vec<OverlayAction>,
    /// The transition in flight, if any.
    pub anim: Option<Anim>,
    /// What the player shows around the prototype.
    pub view: View,
    /// Bumped whenever the shown document or the player's state changes: a cache key.
    pub rev: u64,
    /// The document as the editor has it, the source of every restart.
    source: Option<Arc<Document>>,
    /// The player's own copy: the source with interactions played and variables set.
    design: Option<Document>,
    /// The copy laid out for the screen (in this unit, the design after `play_interactions`).
    doc: Option<Document>,
}

impl PresentPlayer {
    /// A player showing `start` of `doc`.
    pub fn new(doc: &Arc<Document>, start: NodeId, now: f64) -> Self {
        let mut player = Self {
            start,
            current: start,
            history: Vec::new(),
            sections: HashMap::new(),
            arrived: now,
            delays_fired: HashSet::new(),
            videos: Vec::new(),
            overlays: Vec::new(),
            anim: None,
            view: View::default(),
            rev: 0,
            source: None,
            design: None,
            doc: None,
        };
        player.sync(doc, now);
        player
    }

    /// The document laid out for the screen, if the player has one.
    pub fn doc(&self) -> Option<&Document> {
        self.doc.as_ref()
    }

    /// Follow the editor's document: copy it the first time and whenever it changed,
    /// keeping the screen and the history entries that still exist (a deleted screen goes
    /// back to the start). Runtime state set by prototype actions starts over from the edit.
    pub fn sync(&mut self, doc: &Arc<Document>, now: f64) {
        if self
            .source
            .as_ref()
            .is_some_and(|source| Arc::ptr_eq(source, doc))
        {
            return;
        }
        let first = self.source.is_none();
        self.source = Some(Arc::clone(doc));
        self.design = Some(Document::clone(doc));
        self.relayout();
        if first {
            self.arrived = now;
            return;
        }
        if !doc.contains(self.current) {
            if doc.contains(self.start) {
                self.restart(self.start, now);
            }
            return;
        }
        self.history.retain(|visit| doc.contains(visit.frame));
        self.anim = None;
        self.rev += 1;
    }

    /// Lay the player's copy out for the screen: instances play their variants'
    /// interactions. Responsive sizing and fixed layers are later units.
    pub fn relayout(&mut self) {
        let mut design = self.design.clone();
        if let Some(design) = design.as_mut() {
            proto_run::play_interactions(design);
        }
        self.doc = design;
        self.rev += 1;
    }

    /// Show `frame`, remembering the one left, and start its timers.
    pub fn go(&mut self, frame: NodeId, now: f64) {
        self.anim = None;
        self.history.push(Visit {
            frame: self.current,
        });
        self.current = frame;
        self.relayout();
        self.arrive(now);
    }

    /// Go back to the screen before, if any. False with nothing to go back to.
    pub fn back(&mut self, now: f64) -> bool {
        let Some(visit) = self.history.pop() else {
            return false;
        };
        self.anim = None;
        self.current = visit.frame;
        self.relayout();
        self.arrive(now);
        true
    }

    /// Start over at `start` with the document as the editor has it: no history, no
    /// remembered sections, no fired timers and no variables set by the run that ends.
    pub fn restart(&mut self, start: NodeId, now: f64) {
        self.start = start;
        self.current = start;
        self.sections.clear();
        self.history.clear();
        self.anim = None;
        self.videos.clear();
        self.overlays.clear();
        self.design = self.source.as_ref().map(|doc| Document::clone(doc));
        self.relayout();
        self.arrive(now);
    }

    /// Run one prototype action.
    ///
    /// Actions this unit does not port (scroll, open URL, widgets) change nothing and return
    /// [`Step::None`]. Video and overlay actions are queued for the presenter, which owns
    /// their state.
    pub fn step(&mut self, node: NodeId, action: &Action, motion: Motion, now: f64) -> Step {
        match action {
            Action::Navigate { dest, .. } => match self.navigate_target(*dest) {
                Some(frame) => {
                    self.go(frame, now);
                    Step::Screen
                }
                None => Step::None,
            },
            Action::Back => {
                if self.back(now) {
                    Step::Screen
                } else {
                    Step::None
                }
            }
            Action::Conditional { blocks } => {
                let actions = self.branch(blocks);
                let mut step = Step::None;
                for action in &actions {
                    step = step.merge(self.step(node, action, motion, now));
                }
                step
            }
            Action::SetVariable {
                variable,
                value,
                expr,
            } => {
                let Some(design) = self.design.as_mut() else {
                    return Step::None;
                };
                if !proto_run::set_variable(design, self.current, variable, value, expr.as_ref()) {
                    return Step::None;
                }
                self.relayout();
                Step::Variables
            }
            Action::SetVariableMode { collection, mode } => {
                let Some(design) = self.design.as_mut() else {
                    return Step::None;
                };
                if !proto_run::set_mode_by_id(design, self.current, collection, mode) {
                    return Step::None;
                }
                self.relayout();
                Step::Variables
            }
            // The player has no media state: the presenter runs these on its media.
            Action::Video { dest, op, secs } => {
                self.videos.push((*dest, *op, *secs));
                Step::None
            }
            // Nor overlay state: the presenter runs these on its overlays.
            Action::OpenOverlay {
                dest,
                position,
                close_on_outside,
                background,
                offset,
                anchor,
            } => {
                self.overlays.push(OverlayAction::Open {
                    node,
                    dest: *dest,
                    position: *position,
                    close_on_outside: *close_on_outside,
                    background: *background,
                    offset: *offset,
                    anchor: *anchor,
                    motion,
                });
                Step::None
            }
            Action::SwapOverlay { dest } => {
                self.overlays.push(OverlayAction::Swap {
                    node,
                    dest: *dest,
                    motion,
                });
                Step::None
            }
            Action::CloseOverlay => {
                self.overlays.push(OverlayAction::Close);
                Step::None
            }
            _ => Step::None,
        }
    }

    /// Run the key-press interactions of the screen for `key`.
    ///
    /// Hold times, key release and controller buttons belong to the input unit.
    pub fn key(&mut self, key: &str, now: f64) -> Step {
        let mut step = Step::None;
        for (layer, index) in self.key_interactions(key) {
            let Some(interaction) = self
                .doc
                .as_ref()
                .and_then(|doc| doc.node(layer))
                .and_then(|node| node.interactions.get(index))
                .cloned()
            else {
                continue;
            };
            step = step.merge(self.run(layer, &interaction, now));
        }
        step
    }

    /// End a transition whose time is up. Returns the frame it left, for the drawing unit to
    /// settle, or `None` while there is nothing to end.
    pub fn advance(&mut self, now: f64) -> Option<NodeId> {
        let anim = self.anim.as_ref()?;
        if now < anim.started + anim.duration {
            return None;
        }
        let from = anim.from;
        self.anim = None;
        self.rev += 1;
        Some(from)
    }

    /// The soonest after-delay interaction on the screen that has not fired yet, and the
    /// seconds until it is due (zero or less: due now).
    pub fn next_delay(&self, now: f64) -> Option<((NodeId, usize), f64)> {
        let doc = self.doc.as_ref()?;
        let mut next: Option<((NodeId, usize), f64)> = None;
        for id in doc.subtree(self.current) {
            let Some(node) = doc.node(id) else { continue };
            for (index, interaction) in node.interactions.iter().enumerate() {
                if let Trigger::AfterDelay { ms } = &interaction.trigger {
                    if self.delays_fired.contains(&(id, index)) {
                        continue;
                    }
                    let due = self.arrived + f64::from(*ms) / 1000.0 - now;
                    if next.is_none_or(|(_, soonest)| due < soonest) {
                        next = Some(((id, index), due));
                    }
                }
            }
        }
        next
    }

    /// Fire the soonest after-delay interaction if it is due, and run its actions. Returns
    /// whether one fired; each fires once per arrival at the screen.
    pub fn fire_due(&mut self, now: f64) -> bool {
        let Some((key, due)) = self.next_delay(now) else {
            return false;
        };
        if due > 0.0 {
            return false;
        }
        self.delays_fired.insert(key);
        let Some(interaction) = self
            .doc
            .as_ref()
            .and_then(|doc| doc.node(key.0))
            .and_then(|node| node.interactions.get(key.1))
            .cloned()
        else {
            return true;
        };
        self.run(key.0, &interaction, now);
        true
    }

    /// The hotspots of the screen: its visible layers with interactions and their bounds,
    /// bottom-most first. Empty while hotspot hints are turned off.
    pub fn hotspots(&self) -> Vec<(NodeId, Rect)> {
        let Some(doc) = self.doc.as_ref().filter(|_| self.view.hotspot_hints) else {
            return Vec::new();
        };
        proto_run::hotspots(doc, self.current)
    }

    /// The screen arrived: remember the section frames it belongs to, start the after-delay
    /// timers from `now`, and forget the ones the screen left behind.
    fn arrive(&mut self, now: f64) {
        if let Some(doc) = self.doc.as_ref() {
            proto_run::remember_sections(doc, self.current, &mut self.sections);
        }
        self.arrived = now;
        self.delays_fired.clear();
        self.rev += 1;
    }

    /// Where "Navigate to" `dest` goes: a section's remembered frame, else the first frame
    /// in reading order.
    fn navigate_target(&self, dest: NodeId) -> Option<NodeId> {
        self.doc
            .as_ref()
            .and_then(|doc| proto_run::navigate_target(doc, dest, &self.sections))
    }

    /// The actions of the conditional's first block that holds.
    fn branch(&self, blocks: &[ConditionalBlock]) -> Vec<Action> {
        self.doc
            .as_ref()
            .map(|doc| proto_run::branch(doc, self.current, blocks))
            .unwrap_or_default()
    }

    /// Run an interaction's actions, and record its transition when the screen changed.
    fn run(&mut self, node: NodeId, interaction: &Interaction, now: f64) -> Step {
        let from = self.current;
        let motion = Motion {
            transition: interaction.transition,
            dur: f64::from(interaction.duration_ms) / 1000.0,
            easing: interaction.easing,
        };
        let mut step = Step::None;
        for action in &interaction.actions {
            step = step.merge(self.step(node, action, motion, now));
        }
        let duration = motion.dur;
        if duration > 0.0 && self.current != from {
            self.anim = Some(Anim {
                from,
                started: now,
                duration,
            });
        }
        step
    }

    /// The key-press interactions of the screen for `key`, as (layer, index).
    fn key_interactions(&self, key: &str) -> Vec<(NodeId, usize)> {
        let Some(doc) = self.doc.as_ref() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for id in doc.subtree(self.current) {
            let Some(node) = doc.node(id) else { continue };
            for (index, interaction) in node.interactions.iter().enumerate() {
                if matches!(&interaction.trigger, Trigger::KeyPress { key: pressed } if pressed.as_str() == key)
                {
                    out.push((id, index));
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};

    use figcraft_doc::proto::{Easing, Transition};
    use figcraft_doc::NodeKind;
    use figcraft_engine::Session;

    use super::*;

    /// A session's document with two sibling frames on its page.
    fn two_frames() -> (Session, Arc<Document>, NodeId, NodeId) {
        let session = Session::new();
        let mut doc = Document::clone(&session.docs[session.active].doc);
        let page = doc.first_page().unwrap();
        let a = doc
            .create(page, NodeKind::Frame, "A", 0.0, 0.0, 100.0, 100.0)
            .unwrap();
        let b = doc
            .create(page, NodeKind::Frame, "B", 120.0, 0.0, 100.0, 100.0)
            .unwrap();
        (session, Arc::new(doc), a, b)
    }

    fn interaction(trigger: Trigger, actions: Vec<Action>) -> Interaction {
        Interaction {
            trigger,
            actions,
            transition: Transition::Instant,
            duration_ms: 0,
            easing: Easing::Linear,
            delay_ms: 0,
            bound: BTreeMap::new(),
        }
    }

    fn navigate(dest: NodeId) -> Action {
        Action::Navigate {
            dest,
            preserve_scroll: false,
        }
    }

    /// An instant motion, for actions that don't transition.
    fn cut() -> Motion {
        Motion {
            transition: Transition::Instant,
            dur: 0.0,
            easing: Easing::Linear,
        }
    }

    #[test]
    fn a_video_action_is_queued_for_the_presenter() {
        let (_session, doc, a, _b) = two_frames();
        let dest = NodeId(7);
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let action = Action::Video {
            dest,
            op: VideoOp::Play,
            secs: 2.0,
        };
        assert_eq!(
            player.step(a, &action, cut(), 1.0),
            Step::None,
            "the player has no media state"
        );
        assert_eq!(player.videos, vec![(dest, VideoOp::Play, 2.0)]);
    }

    #[test]
    fn an_overlay_action_is_queued_for_the_presenter() {
        let (_session, doc, a, b) = two_frames();
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let action = Action::OpenOverlay {
            dest: b,
            position: OverlayPosition::Center,
            close_on_outside: true,
            background: None,
            offset: Some([4.0, 5.0]),
            anchor: OverlayAnchor::TriggerOutside,
        };
        assert_eq!(player.step(a, &action, cut(), 1.0), Step::None);
        assert!(matches!(
            player.overlays.as_slice(),
            [OverlayAction::Open { node, dest, offset: Some(_), .. }] if *node == a && *dest == b
        ));
        assert_eq!(
            player.step(a, &Action::CloseOverlay, cut(), 2.0),
            Step::None
        );
        assert_eq!(player.overlays.last(), Some(&OverlayAction::Close));
    }

    #[test]
    fn history_pushes_and_back_pops() {
        let (_session, doc, a, b) = two_frames();
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        assert_eq!(player.step(a, &navigate(b), cut(), 1.0), Step::Screen);
        assert_eq!(player.current, b);
        assert_eq!(player.history, [Visit { frame: a }]);
        assert_eq!(player.step(a, &Action::Back, cut(), 2.0), Step::Screen);
        assert_eq!(player.current, a);
        assert!(player.history.is_empty());
        assert_eq!(player.step(a, &Action::Back, cut(), 3.0), Step::None);
        assert_eq!(player.current, a);
    }

    #[test]
    fn restart_clears_the_run() {
        let (_session, doc, a, b) = two_frames();
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        player.step(a, &navigate(b), cut(), 1.0);
        assert!(!player.history.is_empty());
        player.restart(a, 2.0);
        assert_eq!(player.start, a);
        assert_eq!(player.current, a);
        assert!(player.history.is_empty());
        assert!(player.sections.is_empty());
        assert!(player.delays_fired.is_empty());
        assert_eq!(player.arrived, 2.0);
    }

    #[test]
    fn after_delay_fires_once() {
        let (_session, doc, a, _b) = two_frames();
        let mut doc = Document::clone(&doc);
        doc.node_mut(a).unwrap().interactions.push(interaction(
            Trigger::AfterDelay { ms: 100 },
            vec![Action::Back],
        ));
        let doc = Arc::new(doc);
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let Some(((layer, index), due)) = player.next_delay(0.0) else {
            panic!("no delay")
        };
        assert_eq!((layer, index), (a, 0));
        assert!((due - 0.1).abs() < 1e-9);
        assert!(!player.fire_due(0.05));
        assert!(player.fire_due(0.1));
        assert!(!player.fire_due(1.0));
        assert_eq!(player.next_delay(1.0), None);
        assert_eq!(player.delays_fired, HashSet::from([(a, 0)]));
    }

    #[test]
    fn a_section_returns_to_the_frame_it_showed_last() {
        let session = Session::new();
        let mut doc = Document::clone(&session.docs[session.active].doc);
        let page = doc.first_page().unwrap();
        let section = doc
            .create(
                page,
                NodeKind::Section {
                    contents_hidden: false,
                },
                "S",
                0.0,
                0.0,
                300.0,
                300.0,
            )
            .unwrap();
        let a = doc
            .create(section, NodeKind::Frame, "A", 0.0, 0.0, 100.0, 100.0)
            .unwrap();
        let b = doc
            .create(section, NodeKind::Frame, "B", 120.0, 0.0, 100.0, 100.0)
            .unwrap();
        let c = doc
            .create(page, NodeKind::Frame, "C", 400.0, 0.0, 100.0, 100.0)
            .unwrap();
        let doc = Arc::new(doc);
        let mut player = PresentPlayer::new(&doc, c, 0.0);
        player.step(c, &navigate(section), cut(), 1.0);
        assert_eq!(player.current, a);
        player.step(c, &navigate(b), cut(), 2.0);
        assert_eq!(player.sections.get(&section), Some(&b));
        player.step(c, &navigate(c), cut(), 3.0);
        player.step(c, &navigate(section), cut(), 4.0);
        assert_eq!(player.current, b);
    }

    #[test]
    fn key_press_runs_and_its_transition_advances() {
        let (_session, doc, a, b) = two_frames();
        let mut doc = Document::clone(&doc);
        let mut press = interaction(
            Trigger::KeyPress {
                key: "ArrowRight".into(),
            },
            vec![navigate(b)],
        );
        press.duration_ms = 200;
        doc.node_mut(a).unwrap().interactions.push(press);
        let doc = Arc::new(doc);
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        assert_eq!(player.key("ArrowLeft", 1.0), Step::None);
        assert_eq!(player.key("ArrowRight", 1.0), Step::Screen);
        assert_eq!(player.current, b);
        assert_eq!(player.anim.map(|anim| anim.from), Some(a));
        assert_eq!(player.advance(1.1), None);
        assert_eq!(player.advance(1.2), Some(a));
        assert!(player.anim.is_none());
    }
}

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use figcraft_doc::proto::PrototypeSettings;
use figcraft_doc::NodeKind;
use figcraft_geom::{Point, Vec2};
use gpui::{
    canvas, div, point, px, rgba, size, Bounds, Corners, Edges, FocusHandle, Hsla,
    InteractiveElement, IntoElement, MouseButton, PaintQuad, ParentElement, Pixels,
    Point as GPoint, RenderImage, Styled, Window,
};

use super::present::{OverlayState, Presenter};
use super::present_actions::MAX_TEXTURE_SIDE;
use super::present_chrome::{BarState, ChromeAction, PresentBars};
use super::present_draw::{base_parts, overlay_draw, sized_for, to_pixel};
use super::present_layout::{
    Chrome, OverlayPlace, OverlayPlacement, PresentInput, PresentLayout, PresentView,
};
use super::present_media::{apply_media, Media};
// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// The height of the presenter's top bar, which the prototype is laid out below.
///
/// [`PresentBars`] draws the bar this tall; its constant is private to
/// `present_chrome`, so it is repeated here. Keep the two in step.
const TOP_BAR_H: f32 = 40.0;

// ---------------------------------------------------------------------------
// The layer
// ---------------------------------------------------------------------------

/// The present player's drawing layer: the prototype on its device, the bars over it, and the
/// input the presentation takes.
///
/// A plain element rather than an entity, like the canvas layers: the presenter mounts it, it
/// paints what it is given, and it reports what input asked for through its callbacks. The
/// player is shared (`Rc<RefCell<PresentPlayer>>`) rather than copied: the picture is
/// rasterised from the player's laid-out document, which is too big to clone every frame, and
/// the presenter keeps running the model on the same player.
pub struct PresentPlayerLayer {
    /// The player whose screen is drawn.
    player: Rc<RefCell<PresentPlayer>>,
    /// The focus the presentation takes, so keys reach the prototype.
    focus: FocusHandle,
    /// How the prototype is sized in the window.
    view: PresentView,
    /// How far the view is panned into what overflows the window.
    pan: Vec2,
    /// What the bars know at this frame.
    bars: BarState,
    /// The overlays open over the screen.
    overlays: Vec<OverlayState>,
    /// Overlays animating out: when they started closing and their state.
    closing: Vec<(f64, OverlayState)>,
    /// The presenter's clock, for the overlays' progress.
    now: f64,
    /// The video playheads the presenter's actions set, applied to the drawn copy.
    media: BTreeMap<NodeId, Media>,
    /// The smart animate's interpolated screen, while one plays: it is drawn instead of the
    /// screen the player is on.
    smart: Option<Document>,
    /// The presenter, for the sharp detail of the view (it renders off the UI thread).
    presenter: Option<Rc<RefCell<Presenter>>>,
    /// What a bar control asked for.
    on_chrome: Rc<dyn Fn(ChromeAction)>,
    /// What a key press was, in the prototype's key names (`ArrowRight`, `Space`, `K`).
    on_key: Rc<dyn Fn(&str)>,
}

impl PresentPlayerLayer {
    /// A layer drawing `player`'s screen with `bars` over it, taking keys on `focus`.
    pub fn new(player: Rc<RefCell<PresentPlayer>>, focus: FocusHandle, bars: BarState) -> Self {
        Self {
            player,
            focus,
            view: PresentView::default(),
            pan: Vec2::ZERO,
            bars,
            overlays: Vec::new(),
            closing: Vec::new(),
            now: 0.0,
            media: BTreeMap::new(),
            smart: None,
            presenter: None,
            on_chrome: Rc::new(|_| ()),
            on_key: Rc::new(|_| ()),
        }
    }

    /// Sets how the prototype is sized.
    pub fn view(mut self, view: PresentView) -> Self {
        self.view = view;
        self
    }

    /// Sets how far the view is panned into what overflows the window.
    pub fn pan(mut self, pan: Vec2) -> Self {
        self.pan = pan;
        self
    }

    /// Sets the overlays open over the screen and the ones closing, at `now`.
    pub fn overlays(
        mut self,
        overlays: Vec<OverlayState>,
        closing: Vec<(f64, OverlayState)>,
        now: f64,
    ) -> Self {
        self.overlays = overlays;
        self.closing = closing;
        self.now = now;
        self
    }

    /// Sets the video playheads to apply to the drawn copy.
    pub fn media(mut self, media: BTreeMap<NodeId, Media>) -> Self {
        self.media = media;
        self
    }

    /// Sets the smart animate's interpolated screen, while one plays.
    pub fn smart(mut self, smart: Option<Document>) -> Self {
        self.smart = smart;
        self
    }

    /// Sets the presenter the sharp detail is asked of.
    pub fn presenter(mut self, presenter: Option<Rc<RefCell<Presenter>>>) -> Self {
        self.presenter = presenter;
        self
    }

    /// Sets what a bar control asks for.
    pub fn on_chrome(mut self, sink: impl Fn(ChromeAction) + 'static) -> Self {
        self.on_chrome = Rc::new(sink);
        self
    }

    /// Sets what a key press is reported to, in the prototype's key names.
    ///
    /// The presenter maps it back onto the player with its own clock
    /// ([`PresentPlayer::key`]); the layer only translates GPUI's key names.
    pub fn on_key(mut self, sink: impl Fn(&str) + 'static) -> Self {
        self.on_key = Rc::new(sink);
        self
    }

    /// The layer's element: the prototype, then the bars over it.
    pub fn element(self) -> impl IntoElement {
        let Self {
            player,
            focus,
            view,
            pan,
            bars,
            overlays,
            closing,
            now,
            media,
            smart,
            presenter,
            on_chrome,
            on_key,
        } = self;
        let top = if bars.bars_visible() { TOP_BAR_H } else { 0.0 };
        let chrome = PresentBars::new(bars).element(move |action| on_chrome(action));
        let paint_player = Rc::clone(&player);
        let click_focus = focus.clone();
        let has_overlays = !overlays.is_empty() || !closing.is_empty();
        let mut layer = div()
            .id("present-player")
            .debug_selector(|| "present-player".to_owned())
            .absolute()
            .size_full()
            .track_focus(&focus)
            .on_key_down(move |event, _window, _cx| {
                if let Some(key) = prototype_key(&event.keystroke.key) {
                    on_key(&key);
                }
            })
            .on_mouse_down(MouseButton::Left, move |_event, window, cx| {
                click_focus.focus(window, cx);
            })
            .child(
                canvas(
                    |bounds, _window, _app| bounds,
                    move |bounds, _prepainted, window, _app| {
                        paint(
                            &paint_player,
                            view,
                            pan,
                            top,
                            &overlays,
                            &closing,
                            &media,
                            smart.as_ref(),
                            presenter.as_ref(),
                            now,
                            bounds,
                            window,
                        );
                    },
                )
                .absolute()
                .size_full(),
            );
        if has_overlays {
            // The overlays are painted in the canvas above; this marks the
            // frame they are open in, so a window test can see the mount.
            layer = layer.child(
                div()
                    .id("present-overlays")
                    .debug_selector(|| "present-overlays".to_owned())
                    .absolute()
                    .size_full(),
            );
        }
        layer.child(chrome)
    }
}

// ---------------------------------------------------------------------------
// Drawing
// ---------------------------------------------------------------------------

/// Draw one frame of the player: the device's body, the picture, the overlays
/// over it and the glass.
#[expect(
    clippy::too_many_arguments,
    reason = "one drawing pass takes what the layer holds: the player, the view, the overlays and the clock"
)]
fn paint(
    player: &Rc<RefCell<PresentPlayer>>,
    view: PresentView,
    pan: Vec2,
    top: f32,
    overlays: &[OverlayState],
    closing: &[(f64, OverlayState)],
    media: &BTreeMap<NodeId, Media>,
    smart: Option<&Document>,
    presenter: Option<&Rc<RefCell<Presenter>>>,
    now: f64,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let Ok(player) = player.try_borrow() else {
        return;
    };
    let Some(doc) = player.doc() else { return };
    // The playheads the actions set are drawn, not written back: the player's
    // document stays the design's. A smart animate draws its interpolated
    // screen instead of the one the player is on. These documents are large, so
    // clone only when there is a playhead to apply.
    let chosen = smart.unwrap_or(doc);
    let mut display;
    let doc = if media.is_empty() {
        chosen
    } else {
        display = chosen.clone();
        apply_media(media, &mut display);
        &display
    };
    let live = figcraft_render::Live {
        time: now,
        pointer: None,
    };
    let frame = player.current;
    let Some(frame_bounds) = doc.world_bounds(frame) else {
        return;
    };
    let settings = page_settings(doc, frame);
    let area = Rect::new(
        0.0,
        f64::from(top),
        f64::from(bounds.size.width),
        // The bar takes `top` off the height: keeping the full height would
        // fit the screen into a region that runs past the window's bottom.
        (f64::from(bounds.size.height) - f64::from(top)).max(0.0),
    );
    let layout = PresentLayout::of(&PresentInput {
        frame: frame_bounds,
        area,
        settings: &settings,
        view,
        chrome: Chrome::FULL,
        pan,
        ppp: f64::from(window.scale_factor()),
    });
    let origin = point(f32::from(bounds.origin.x), f32::from(bounds.origin.y));
    // What the Inspect panel shows: the top-most layer under the pointer, while it is over
    // the screen.
    if let Some(presenter) = presenter {
        if let Ok(mut presenter) = presenter.try_borrow_mut() {
            let pointer = window.mouse_position();
            let q = Point::new(f64::from(pointer.x), f64::from(pointer.y));
            // Assigned every frame, including on a miss: keeping the last hit
            // would leave the Inspect panel showing a layer the pointer left.
            presenter.inspected = if layout.clip.contains(q) {
                let page = layout.place.page(q);
                super::present::layer_at(doc, frame, &layout.place, page)
            } else {
                None
            };
        }
    }
    layout.paint_body(origin, window);
    // A smart-animate frame renders at the detail resolution the last frame's cost chose.
    let smart_detail = if smart.is_some() {
        presenter
            .and_then(|presenter| {
                presenter
                    .try_borrow()
                    .ok()
                    .map(|presenter| presenter.anim_detail)
            })
            .unwrap_or(1.0)
    } else {
        1.0
    };
    let started = std::time::Instant::now();
    let pixmap = figcraft_render::render_node_at(doc, frame, layout.scale * smart_detail, live);
    let cost_ms = started.elapsed().as_secs_f64() * 1000.0;
    if let Some(pixmap) = pixmap {
        if let Some(image) = crate::canvas_render::to_render_image(&pixmap) {
            let ppp = f64::from(window.scale_factor());
            // The picture starts at the export bounds' top-left, which effects can push past
            // the frame's own box; placing those bounds keeps the pixels on the frame.
            let picture = figcraft_render::export_bounds(doc, frame).unwrap_or(frame_bounds);
            let base = layout.place.rect(picture);
            // One shift for both, so the detail (on the base texture's pixel grid) stays in
            // line.
            let shift = to_pixel(Point::new(base.x0, base.y0), ppp);
            let whole = sized_for(moved(base, shift), image_size(&image), ppp);
            // The sharp detail replaces the part of the view the capped texture can't hold:
            // the base is drawn only around it, since both start from a transparent pixmap
            // and a translucent layer drawn over one would count twice.
            let detail = presenter.and_then(|presenter| {
                let mut presenter = presenter.try_borrow_mut().ok()?;
                let shown = layout.clip.intersect(base);
                if !(shown.width() > 0.0 && shown.height() > 0.0) {
                    return None;
                }
                let min = layout.place.page(Point::new(shown.x0, shown.y0));
                let max = layout.place.page(Point::new(shown.x1, shown.y1));
                let visible = Rect::new(min.x, min.y, max.x, max.y);
                let px = layout.scale * ppp;
                let moving = presenter.detail_moving(visible, px);
                let asked = presenter.detail_texture(
                    doc,
                    frame,
                    px,
                    picture,
                    visible,
                    moving,
                    now,
                    MAX_TEXTURE_SIDE - 2.0,
                )?;
                let rect = sized_for(
                    moved(layout.place.rect(asked.bounds), shift),
                    image_size(&asked.image),
                    ppp,
                );
                let waiting = presenter.detail_asked.is_some_and(|a| {
                    presenter
                        .detail_worker
                        .as_ref()
                        .is_some_and(|worker| worker.waiting(a.seq))
                });
                if waiting {
                    window.request_animation_frame();
                }
                Some((rect, asked.image))
            });
            let hole = detail
                .as_ref()
                .map(|(rect, _)| layout.clip.intersect(*rect));
            for part in base_parts(layout.clip, hole) {
                let _ = window.paint_image(
                    quad(part, origin),
                    quad(whole, origin),
                    Corners::all(px(0.0)),
                    image.clone(),
                    0,
                    false,
                );
            }
            if let Some((rect, image)) = detail {
                let _ = window.paint_image(
                    quad(layout.clip, origin),
                    quad(rect, origin),
                    Corners::all(px(0.0)),
                    image,
                    0,
                    false,
                );
            }
        }
    }
    if smart.is_some() {
        // The frame's cost lowers the next smart frame's resolution.
        if let Some(presenter) = presenter {
            if let Ok(mut presenter) = presenter.try_borrow_mut() {
                presenter.note_anim_frame(now, Some(cost_ms));
            }
        }
    }
    paint_overlays(&layout, doc, overlays, closing, now, origin, window);
    layout.paint_glass(origin, window);
}

/// Draw the overlays over the screen, each in its opening (or closing) transition:
/// its background, then its picture at the transition's offset and opacity.
///
/// The places come from the layout ([`PresentLayout::place_overlays`]); a closing
/// overlay draws first, reversed from where its opening got to.
fn paint_overlays(
    layout: &PresentLayout,
    doc: &Document,
    overlays: &[OverlayState],
    closing: &[(f64, OverlayState)],
    now: f64,
    origin: GPoint<f32>,
    window: &mut Window,
) {
    let mut placed_layout = layout.clone();
    let inputs: Vec<OverlayPlacement> = overlays.iter().map(OverlayPlacement::from).collect();
    let closing_inputs: Vec<OverlayPlacement> = closing
        .iter()
        .map(|(_, overlay)| OverlayPlacement::from(overlay))
        .collect();
    placed_layout.place_overlays(doc, &inputs, &closing_inputs);
    let mut states: Vec<(f64, OverlayState)> = overlays
        .iter()
        .map(|overlay| (overlay.progress(now), overlay.clone()))
        .collect();
    let mut placed: Vec<OverlayPlace> = placed_layout.overlays.clone();
    for ((at, overlay), place) in closing.iter().zip(placed_layout.closing.iter()) {
        if now - at >= overlay.dur {
            continue;
        }
        states.insert(0, (overlay.closing_progress(*at, now), overlay.clone()));
        placed.insert(0, *place);
    }
    let ppp = f64::from(window.scale_factor());
    let clip = quad(layout.screen, origin);
    for ((raw, overlay), place) in states.iter().zip(placed.iter()) {
        if let Some(color) = overlay.background {
            window.paint_quad(PaintQuad {
                bounds: clip,
                corner_radii: Corners::all(px(0.0)),
                background: engine_color(color).alpha(*raw as f32).into(),
                border_widths: Edges::all(px(0.0)),
                border_color: Hsla::transparent_black(),
                border_style: Default::default(),
            });
        }
        let Some(bounds) = doc.world_bounds(place.id) else {
            continue;
        };
        let Some(pixmap) = figcraft_render::render_node_at(
            doc,
            place.id,
            layout.scale * ppp,
            figcraft_render::Live {
                time: now,
                pointer: None,
            },
        ) else {
            continue;
        };
        let Some(image) = crate::canvas_render::to_render_image(&pixmap) else {
            continue;
        };
        let size = image.size(0);
        let draw = overlay_draw(
            *raw,
            overlay.placement_at(*raw),
            place.place.rect(bounds),
            (u32::from(size.width) as f32, u32::from(size.height) as f32),
            ppp,
            place.rect,
        );
        let image = super::present_draw::faded(image, draw.alpha);
        let _ = window.paint_image(
            clip,
            quad(draw.rect, origin),
            Corners::all(px(0.0)),
            image,
            0,
            false,
        );
    }
}

/// An engine colour as GPUI sees it: through its 8-bit channels, as the
/// engine quantises them.
fn engine_color(color: figcraft_doc::color::Color) -> Hsla {
    let [r, g, b, a] = color.to_rgba8();
    Hsla::from(rgba(
        (u32::from(r) << 24) | (u32::from(g) << 16) | (u32::from(b) << 8) | u32::from(a),
    ))
}

/// `r` in window coordinates, offset by the canvas's origin.
fn quad(r: Rect, origin: GPoint<f32>) -> Bounds<Pixels> {
    Bounds::new(
        point(px(r.x0 as f32 + origin.x), px(r.y0 as f32 + origin.y)),
        size(px(r.width() as f32), px(r.height() as f32)),
    )
}

/// `r` moved by `v`.
fn moved(r: Rect, v: Vec2) -> Rect {
    Rect::new(r.x0 + v.x, r.y0 + v.y, r.x1 + v.x, r.y1 + v.y)
}

/// An image's size in pixels.
fn image_size(image: &Arc<RenderImage>) -> (f32, f32) {
    let size = image.size(0);
    (u32::from(size.width) as f32, u32::from(size.height) as f32)
}

/// The prototype settings of the page holding `id` (the defaults when there is none).
fn page_settings(doc: &Document, id: NodeId) -> PrototypeSettings {
    doc.page_of(id)
        .and_then(|page| doc.node(page))
        .and_then(|node| match &node.kind {
            NodeKind::Page { prototype, .. } => Some(prototype.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Keys
// ---------------------------------------------------------------------------

/// The prototype's name for a GPUI key, when it has one.
///
/// GPUI names keys lower-cased (`"right"`, `"space"`, `"k"`); prototype interactions are
/// authored with figcraft's names (`"ArrowRight"`, `"Space"`, `"K"`). Keys with no prototype
/// name (modifiers, function keys) are `None`.
fn prototype_key(key: &str) -> Option<String> {
    let name = match key {
        "left" => "ArrowLeft",
        "right" => "ArrowRight",
        "up" => "ArrowUp",
        "down" => "ArrowDown",
        "home" => "Home",
        "end" => "End",
        "pageup" => "PageUp",
        "pagedown" => "PageDown",
        "backspace" => "Backspace",
        "delete" | "del" => "Delete",
        "enter" | "return" => "Enter",
        "tab" => "Tab",
        "escape" | "esc" => "Escape",
        "space" => "Space",
        _ => return single_char(key),
    };
    Some(name.to_owned())
}

/// A one-character key's name as figcraft writes it: upper-cased (`"k"` → `"K"`).
fn single_char(key: &str) -> Option<String> {
    let mut chars = key.chars();
    let c = chars.next()?;
    chars.next().is_none().then(|| c.to_uppercase().to_string())
}

// ---------------------------------------------------------------------------
// The layer's tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod layer_tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use figcraft_doc::NodeKind;
    use figcraft_engine::Session;
    use gpui::{point, px, Context, Modifiers, Render, TestAppContext, VisualTestContext, Window};

    use super::*;

    /// A player on a fresh document with one frame, and the bars for it.
    fn player() -> (Rc<RefCell<PresentPlayer>>, BarState) {
        let session = Session::new();
        let mut doc = Document::clone(&session.docs[session.active].doc);
        let page = doc.first_page().unwrap();
        let frame = doc
            .create(page, NodeKind::Frame, "Home", 0.0, 0.0, 400.0, 800.0)
            .unwrap();
        let doc = Arc::new(doc);
        let player = PresentPlayer::new(&doc, frame, 0.0);
        let bars = BarState::new(&[frame], frame, PrototypeSettings::default());
        (Rc::new(RefCell::new(player)), bars)
    }

    /// The layer on its own, in a window.
    struct LayerView {
        player: Rc<RefCell<PresentPlayer>>,
        focus: FocusHandle,
        bars: BarState,
        keys: Rc<RefCell<Vec<String>>>,
    }

    impl Render for LayerView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            let keys = Rc::clone(&self.keys);
            div().w(px(1200.0)).h(px(900.0)).child(
                PresentPlayerLayer::new(
                    Rc::clone(&self.player),
                    self.focus.clone(),
                    self.bars.clone(),
                )
                .on_key(move |key| keys.borrow_mut().push(key.to_owned()))
                .element(),
            )
        }
    }

    /// The layer drawn in a window of its own, and the keys it reported.
    fn open_layer(cx: &mut TestAppContext) -> (&mut VisualTestContext, Rc<RefCell<Vec<String>>>) {
        let (player, bars) = player();
        let keys = Rc::new(RefCell::new(Vec::new()));
        let collected = Rc::clone(&keys);
        let (view, window) = crate::engine::ui::test_window(cx, move |_, cx| LayerView {
            player,
            focus: cx.focus_handle(),
            bars,
            keys,
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        (window, collected)
    }

    #[gpui::test]
    fn the_layer_draws_the_prototype_and_its_bars(cx: &mut TestAppContext) {
        let (window, _keys) = open_layer(cx);
        let bounds = window
            .debug_bounds("present-player")
            .expect("the player is laid out");
        assert_eq!(
            (f32::from(bounds.size.width), f32::from(bounds.size.height)),
            (1200.0, 900.0),
            "the layer fills the window it is drawn in"
        );
        for id in [
            "present-top-bar",
            "present-nav-bar",
            "present-back",
            "present-next",
            "present-counter",
            "present-device",
            "present-scale",
        ] {
            assert!(window.debug_bounds(id).is_some(), "{id} is drawn");
        }
    }

    #[gpui::test]
    fn a_key_press_is_reported_in_the_prototypes_name(cx: &mut TestAppContext) {
        let (window, keys) = open_layer(cx);
        let bounds = window
            .debug_bounds("present-player")
            .expect("the player is laid out");
        window.simulate_click(bounds.center(), Modifiers::none());
        window.run_until_parked();
        window.simulate_keystrokes("right");
        window.run_until_parked();
        assert_eq!(
            keys.borrow().first().map(String::as_str),
            Some("ArrowRight")
        );
    }

    /// A view drawing the layer with overlays the test can change between draws.
    struct OverlayView {
        player: Rc<RefCell<PresentPlayer>>,
        focus: FocusHandle,
        bars: BarState,
        overlays: Rc<RefCell<Vec<OverlayState>>>,
        media: BTreeMap<NodeId, Media>,
    }

    impl Render for OverlayView {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().w(px(1200.0)).h(px(900.0)).child(
                PresentPlayerLayer::new(
                    Rc::clone(&self.player),
                    self.focus.clone(),
                    self.bars.clone(),
                )
                .overlays(self.overlays.borrow().clone(), Vec::new(), 1.0)
                .media(self.media.clone())
                .element(),
            )
        }
    }

    #[gpui::test]
    fn an_open_overlay_is_mounted_over_the_player(cx: &mut TestAppContext) {
        let session = Session::new();
        let mut doc = Document::clone(&session.docs[session.active].doc);
        let page = doc.first_page().unwrap();
        let frame = doc
            .create(page, NodeKind::Frame, "Home", 0.0, 0.0, 400.0, 800.0)
            .unwrap();
        let overlay = doc
            .create(page, NodeKind::Frame, "Overlay", 50.0, 50.0, 200.0, 100.0)
            .unwrap();
        let doc = Arc::new(doc);
        let player = Rc::new(RefCell::new(PresentPlayer::new(&doc, frame, 0.0)));
        let bars = BarState::new(&[frame], frame, PrototypeSettings::default());
        let overlays = Rc::new(RefCell::new(Vec::new()));
        let shown = Rc::clone(&overlays);
        let (view, window) = crate::engine::ui::test_window(cx, move |_, cx| OverlayView {
            player,
            focus: cx.focus_handle(),
            bars,
            overlays: shown,
            media: BTreeMap::new(),
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("present-overlays").is_none(),
            "no overlay is open"
        );
        overlays
            .borrow_mut()
            .push(OverlayState::new(overlay, 0.0, 0.0));
        window.update(|_, app| view.update(app, |_, cx| cx.notify()));
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("present-overlays").is_some(),
            "the overlay layer is mounted over the player"
        );
    }

    #[gpui::test]
    fn a_media_playhead_is_drawn_without_writing_back(cx: &mut TestAppContext) {
        use figcraft_doc::color::{ImageScaleMode, Paint, Playhead};

        let session = Session::new();
        let mut doc = Document::clone(&session.docs[session.active].doc);
        let page = doc.first_page().unwrap();
        let frame = doc
            .create(page, NodeKind::Frame, "Home", 0.0, 0.0, 400.0, 800.0)
            .unwrap();
        let layer = doc
            .create(frame, NodeKind::Rectangle, "Video", 0.0, 0.0, 100.0, 100.0)
            .unwrap();
        doc.images.insert(
            "img".to_owned(),
            figcraft_doc::ImageData::new(Arc::new(Vec::new()), 1, 1),
        );
        doc.get_mut(layer).unwrap().fills = vec![Paint::image("img", ImageScaleMode::Fill)];
        let doc = Arc::new(doc);
        let player = Rc::new(RefCell::new(PresentPlayer::new(&doc, frame, 0.0)));
        let drawn = Rc::clone(&player);
        let bars = BarState::new(&[frame], frame, PrototypeSettings::default());
        let media = BTreeMap::from([(
            layer,
            Media {
                playhead: Some(Playhead {
                    offset: 1.0,
                    playing: true,
                }),
                muted: None,
            },
        )]);
        let (view, window) = crate::engine::ui::test_window(cx, move |_, cx| OverlayView {
            player,
            focus: cx.focus_handle(),
            bars,
            overlays: Rc::new(RefCell::new(Vec::new())),
            media,
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| view.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("present-player").is_some(),
            "the player draws with a media playhead"
        );
        let player = drawn.borrow();
        let doc = player.doc().expect("the player's copy");
        let fill = match &doc.node(layer).expect("the layer").fills[0].kind {
            figcraft_doc::color::PaintKind::Image(img) => img,
            _ => panic!("the fill is an image"),
        };
        assert_eq!(
            fill.video.playhead, None,
            "the drawn playhead is not written back"
        );
    }

    #[test]
    fn gpui_keys_map_to_the_prototypes_names() {
        assert_eq!(prototype_key("right").as_deref(), Some("ArrowRight"));
        assert_eq!(prototype_key("space").as_deref(), Some("Space"));
        assert_eq!(prototype_key("k").as_deref(), Some("K"));
        assert_eq!(prototype_key("shift"), None);
    }
}
