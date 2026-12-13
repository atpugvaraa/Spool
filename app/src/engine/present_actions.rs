//! Present actions: running a prototype action.
//!
//! Ported from figcraft's `ui-egui/src/present/actions.rs`, model only: the part of the
//! presenter's `fire_from` that runs an interaction's actions ([`PresentPlayer::fire`]) and the
//! action match itself ([`PresentPlayer::perform`], the vendor's `perform_at`).
//!
//! What runs here:
//!
//! - Navigate (through `proto_run::navigate_target`, so a section goes to the frame it showed
//!   last) and Back.
//! - Conditional: the actions of the first block whose condition holds
//!   (`proto_run::branch`), capped at [`MAX_ACTION_DEPTH`] as the vendor caps it.
//! - SetVariable and SetVariableMode, delegated to [`PresentPlayer::step`], which owns the
//!   player's copy of the document.
//! - Open URL: a web or mail link is kept, as the vendor keeps it, and marked the viewer's own
//!   only when direct input asked for it.
//!
//! Actions whose runtime the player does not own yet (overlays, scrolling, Change to, video)
//! are not dropped: they are reported as [`Deferred`] for the unit that will run them.
//! Gesture delays and their waiting queue, the temporary press snapshot, widget events, media
//! and every pixel are declared, not ported in this unit.

use figcraft_doc::proto::{Action, Trigger, MAX_ACTION_DEPTH};
use figcraft_doc::NodeId;
use figcraft_engine::doc_urls;
use figcraft_engine::proto_run;
use figcraft_geom::Rect;

use super::present_player::{Anim, Motion, PresentPlayer, Step};

/// Who fired an interaction's actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// The viewer's own input just now (a click, press, drag or key).
    Input,
    /// A delay, a hover or a timer: it fired without the viewer asking.
    Timer,
}

/// A URL a prototype action opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    /// The URL as authored.
    pub url: String,
    /// In a new tab or window, or in place of the prototype where the viewer can be sent
    /// elsewhere.
    pub new_tab: bool,
    /// The viewer's own input asked for it, not a delay or a hover.
    pub asked: bool,
}

/// An action the player's model cannot run yet: the unit that owns it runs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Deferred {
    /// The layer whose interaction fired it.
    pub node: NodeId,
    /// The action as authored.
    pub action: Action,
}

/// What running an interaction's actions changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ActionRun {
    /// The furthest-reaching change to the player's model.
    pub step: Step,
    /// The links the actions opened, in the order they ran.
    pub links: Vec<Link>,
    /// The actions left for the units that own them, in the order they ran.
    pub deferred: Vec<Deferred>,
}

impl ActionRun {
    /// Whether anything ran.
    pub fn changed(&self) -> bool {
        self.step != Step::None || !self.links.is_empty() || !self.deferred.is_empty()
    }

    /// Keep the furthest-reaching of two steps: a screen change hides a variable change.
    fn merge(&mut self, step: Step) {
        self.step = match (self.step, step) {
            (Step::Screen, _) | (_, Step::Screen) => Step::Screen,
            (Step::Variables, _) | (_, Step::Variables) => Step::Variables,
            _ => Step::None,
        };
    }

    fn defer(&mut self, node: NodeId, action: &Action) {
        self.deferred.push(Deferred {
            node,
            action: action.clone(),
        });
    }
}

impl PresentPlayer {
    /// Run one prototype action, as the vendor's `perform` does, and report what it changed.
    ///
    /// `node` is the layer whose interaction fired it: a Conditional resolves variables in its
    /// modes and Change to changes its instance. The transition, the screen rect and the easing
    /// the vendor also passes belong to the units not ported here.
    pub fn perform(&mut self, node: NodeId, action: &Action, now: f64) -> ActionRun {
        let mut run = ActionRun::default();
        self.perform_at(node, action, Motion::CUT, now, 0, &mut run);
        run
    }

    /// Fire interaction `k` on `node`: run its actions now, and mark the links it opens as the
    /// viewer's own when `origin` is input and the trigger is a direct one.
    ///
    /// A delayed trigger's waiting queue is not in this model: the caller waits and fires it.
    pub fn fire(&mut self, node: NodeId, k: usize, now: f64, origin: Origin) -> ActionRun {
        let Some(interaction) = self
            .doc()
            .and_then(|doc| doc.node(node))
            .and_then(|node| node.interactions.get(k))
            .cloned()
        else {
            return ActionRun::default();
        };
        let from = self.current;
        let mut run = ActionRun::default();
        let motion = Motion {
            transition: interaction.transition,
            dur: f64::from(interaction.duration_ms) / 1000.0,
            easing: interaction.easing,
        };
        for action in &interaction.actions {
            self.perform_at(node, action, motion, now, 0, &mut run);
        }
        let asked = origin == Origin::Input
            && matches!(
                &interaction.trigger,
                Trigger::OnClick
                    | Trigger::OnPress
                    | Trigger::OnDrag
                    | Trigger::MouseDown
                    | Trigger::MouseUp
                    | Trigger::KeyPress { .. }
                    | Trigger::KeyRelease { .. }
            );
        for link in &mut run.links {
            link.asked = asked;
        }
        let duration = f64::from(interaction.duration_ms) / 1000.0;
        if duration > 0.0 && self.current != from {
            self.anim = Some(Anim {
                from,
                started: now,
                duration,
            });
        }
        run
    }

    /// One action; `depth` counts the conditionals it is inside.
    fn perform_at(
        &mut self,
        node: NodeId,
        action: &Action,
        motion: Motion,
        now: f64,
        depth: usize,
        run: &mut ActionRun,
    ) {
        match action {
            Action::Navigate { dest, .. } => {
                let target = self
                    .doc()
                    .and_then(|doc| proto_run::navigate_target(doc, *dest, &self.sections));
                let Some(frame) = target else { return };
                if frame == self.current {
                    return;
                }
                self.go(frame, now);
                run.merge(Step::Screen);
            }
            // With no overlay state in this model, Back pops the screen history; the overlay
            // unit closes an overlay first.
            Action::Back => {
                if self.back(now) {
                    run.merge(Step::Screen);
                }
            }
            Action::OpenOverlay { dest, .. } | Action::SwapOverlay { dest } => {
                if self.doc().is_some_and(|doc| doc.contains(*dest)) {
                    run.defer(node, action);
                }
            }
            Action::ChangeTo { dest } => {
                let changes = self.doc().is_some_and(|doc| {
                    proto_run::change_to_target(doc, node, *dest).is_some() && doc.contains(*dest)
                });
                if changes {
                    run.defer(node, action);
                }
            }
            Action::OpenUrl { url, new_tab } => {
                // The URL comes from the document and the action fires from whatever trigger
                // the prototype sets, so no click is implied: only a web or mail link is kept,
                // as not the viewer's doing until `fire` says otherwise.
                if doc_urls::openable(url) {
                    run.links.push(Link {
                        url: url.clone(),
                        new_tab: *new_tab,
                        asked: false,
                    });
                }
            }
            Action::SetVariable { .. } | Action::SetVariableMode { .. } => {
                run.merge(self.step(node, action, motion, now));
            }
            Action::Conditional { blocks } => {
                if depth >= MAX_ACTION_DEPTH {
                    return;
                }
                let actions = self
                    .doc()
                    .map(|doc| proto_run::branch(doc, node, blocks))
                    .unwrap_or_default();
                for action in &actions {
                    self.perform_at(node, action, motion, now, depth + 1, run);
                }
            }
            Action::CloseOverlay | Action::ScrollTo { .. } | Action::Video { .. } => {
                run.defer(node, action);
            }
        }
    }
}

/// The largest texture the presenter renders, in pixels: 4096 × 4096.
const MAX_TEXTURE_PIXELS: f64 = 16_777_216.0;

/// The largest texture side the renderer makes, in pixels: it clamps a pixmap to 16 384 a side.
pub const MAX_TEXTURE_SIDE: f64 = 16_384.0;

/// The pixel scale to render `bounds` at `px`, capped so the texture fits `side` pixels a side
/// and [`MAX_TEXTURE_PIXELS`] in all.
pub fn texture_scale_for(bounds: Rect, px: f64, side: f64) -> f64 {
    let (w, h) = (bounds.width().max(1.0), bounds.height().max(1.0));
    let s = px
        .min(side / w.max(h))
        .min((MAX_TEXTURE_PIXELS / (w * h)).sqrt());
    if s.is_finite() && s > 0.0 {
        s
    } else {
        1e-3
    }
}

/// The most pixels a detail's margin grows it to (see [`detail_plan`]): half the whole-frame
/// cap, since the whole texture, the detail texture and the worker's render and its converted
/// image of the detail are held at once.
const MAX_DETAIL_PIXELS: f64 = MAX_TEXTURE_PIXELS / 2.0;

/// The page area to draw at the full pixel scale `px` over the whole frame's capped texture,
/// when that texture is below `px`: the part in `visible` with a margin (a quarter of its size
/// each way, shrunk until the area makes a texture the GPU takes of at most
/// [`MAX_DETAIL_PIXELS`]), inside `bounds`. `None` when the whole frame is already at `px`, or
/// nothing of it is in view. When the view alone is past the caps it is returned all the same,
/// and drawn at the scale [`texture_scale_for`] gives it (so a view up to [`MAX_TEXTURE_PIXELS`]
/// stays at `px`). Its edges sit on the device pixels counted from `bounds`' corner, where the
/// whole frame's texture starts, so drawn on whole device pixels the two line up.
pub fn detail_plan(bounds: Rect, visible: Rect, px: f64, side: f64) -> Option<Rect> {
    if texture_scale_for(bounds, px, side) >= px || !(px.is_finite() && px > 0.0) {
        return None;
    }
    let view = visible.intersect(bounds);
    if !(view.width() > 0.0
        && view.height() > 0.0
        && view.width().is_finite()
        && view.height().is_finite())
    {
        return None;
    }
    // Grown out to the grid (never inside the view, so a still view keeps being covered).
    let on_grid = |r: Rect| {
        let (o, px1) = ((bounds.x0, bounds.y0), 1.0 / px);
        let (x0, y0) = (
            o.0 + ((r.x0 - o.0) * px).floor() * px1,
            o.1 + ((r.y0 - o.1) * px).floor() * px1,
        );
        let (x1, y1) = (
            o.0 + ((r.x1 - o.0) * px).ceil() * px1,
            o.1 + ((r.y1 - o.1) * px).ceil() * px1,
        );
        Rect::new(
            x0.min(r.x0),
            y0.min(r.y0),
            x1.max(r.x1).min(bounds.x1),
            y1.max(r.y1).min(bounds.y1),
        )
    };
    let fits = |r: &Rect| {
        r.width() * px <= side && r.height() * px <= side && r.area() * px * px <= MAX_DETAIL_PIXELS
    };
    let mut margin = 0.25;
    for _ in 0..8 {
        let r = on_grid(
            view.inflate(view.width() * margin, view.height() * margin)
                .intersect(bounds),
        );
        if fits(&r) {
            return Some(r);
        }
        margin /= 2.0;
    }
    Some(on_grid(view))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;

    use figcraft_doc::proto::{ConditionalBlock, Easing, Interaction, Transition, VideoOp};
    use figcraft_doc::{Document, NodeKind};
    use figcraft_engine::Session;

    use super::*;

    #[test]
    fn a_pixel_scale_is_capped_by_the_gpu_and_by_the_total_pixels() {
        let small = Rect::new(0.0, 0.0, 100.0, 50.0);
        assert_eq!(
            texture_scale_for(small, 2.0, 8192.0),
            2.0,
            "a small frame keeps its scale"
        );
        let wide = Rect::new(0.0, 0.0, 8192.0, 10.0);
        assert_eq!(
            texture_scale_for(wide, 4.0, 8192.0),
            1.0,
            "the longer side is capped"
        );
        let big = Rect::new(0.0, 0.0, 4096.0, 4096.0);
        let s = texture_scale_for(big, 4.0, 8192.0);
        assert!(s <= (MAX_TEXTURE_PIXELS / (4096.0 * 4096.0)).sqrt());
        assert!(s > 0.0);
        assert_eq!(texture_scale_for(small, 0.0, 8192.0), 1e-3);
        assert_eq!(texture_scale_for(small, 2.0, 0.0), 1e-3);
        let dot = Rect::new(0.0, 0.0, 0.0, 0.0);
        assert_eq!(
            texture_scale_for(dot, 2.0, 8192.0),
            2.0,
            "a zero-size frame counts as one pixel"
        );
    }

    #[test]
    fn a_tall_frame_gets_a_detail_over_the_view_at_device_scale() {
        let bounds = Rect::new(0.0, 0.0, 1440.0, 9701.0);
        let visible = Rect::new(0.0, 0.0, 1440.0, 860.0);
        let side = 16_382.0;
        assert!(
            texture_scale_for(bounds, 2.0, side) < 1.1,
            "the whole frame is capped below device scale"
        );
        let r = detail_plan(bounds, visible, 2.0, side).expect("a capped frame gets a detail");
        assert!(
            r.x0 <= visible.x0 && r.y0 <= visible.y0 && r.x1 >= visible.x1 && r.y1 >= visible.y1,
            "it covers the view: {r:?}"
        );
        assert!(
            r.x0 >= bounds.x0 && r.y0 >= bounds.y0 && r.x1 <= bounds.x1 && r.y1 <= bounds.y1,
            "it stays inside the frame: {r:?}"
        );
        assert!(r.width() * 2.0 <= side && r.height() * 2.0 <= side);
        assert!(r.width() * r.height() * 4.0 <= MAX_DETAIL_PIXELS);
        let small = Rect::new(0.0, 0.0, 1440.0, 900.0);
        assert!(
            detail_plan(small, Rect::new(0.0, 0.0, 1440.0, 860.0), 2.0, side).is_none(),
            "a frame that already fits needs no detail"
        );
    }

    #[test]
    fn a_detail_plan_refuses_what_is_not_in_view_and_keeps_the_edge() {
        let bounds = Rect::new(0.0, 0.0, 1440.0, 9701.0);
        let side = 16_382.0;
        for v in [
            Rect::new(0.0, 10_000.0, 1440.0, 11_000.0),
            Rect::new(0.0, 100.0, 0.0, 100.0),
        ] {
            assert!(detail_plan(bounds, v, 2.0, side).is_none(), "{v:?}");
        }
        for px in [0.0, -1.0, f64::NAN] {
            assert!(
                detail_plan(bounds, Rect::new(0.0, 0.0, 1440.0, 860.0), px, side).is_none(),
                "{px}"
            );
        }
        // Partly outside: the part inside, never past the frame's top.
        let r = detail_plan(bounds, Rect::new(0.0, -500.0, 1440.0, 360.0), 2.0, side)
            .expect("a partly visible view still gets a detail");
        assert!(r.y0 == 0.0 && r.y1 >= 360.0, "{r:?}");
    }

    /// A document with two sibling frames on its page.
    fn two_frames() -> (Arc<Document>, NodeId, NodeId) {
        let session = Session::new();
        let mut doc = Document::clone(&session.docs[session.active].doc);
        let page = doc.first_page().unwrap();
        let a = doc
            .create(page, NodeKind::Frame, "A", 0.0, 0.0, 100.0, 100.0)
            .unwrap();
        let b = doc
            .create(page, NodeKind::Frame, "B", 120.0, 0.0, 100.0, 100.0)
            .unwrap();
        (Arc::new(doc), a, b)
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

    fn with_interaction(doc: &Arc<Document>, node: NodeId, it: Interaction) -> Arc<Document> {
        let mut doc = Document::clone(doc);
        doc.node_mut(node).unwrap().interactions.push(it);
        Arc::new(doc)
    }

    #[test]
    fn navigate_goes_and_back_returns() {
        let (doc, a, b) = two_frames();
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let run = player.perform(a, &navigate(b), 1.0);
        assert_eq!(run.step, Step::Screen);
        assert!(run.changed());
        assert_eq!(player.current, b);
        assert_eq!(player.history.len(), 1);
        assert_eq!(player.perform(b, &Action::Back, 2.0).step, Step::Screen);
        assert_eq!(player.current, a);
        assert_eq!(player.perform(a, &Action::Back, 3.0).step, Step::None);
    }

    #[test]
    fn navigating_to_the_screen_shown_does_nothing() {
        let (doc, a, _b) = two_frames();
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let run = player.perform(a, &navigate(a), 1.0);
        assert_eq!(run.step, Step::None);
        assert!(!run.changed());
        assert!(player.history.is_empty());
    }

    #[test]
    fn a_conditional_runs_the_block_that_holds() {
        let (doc, a, b) = two_frames();
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let action = Action::Conditional {
            blocks: vec![ConditionalBlock {
                condition: None,
                actions: vec![navigate(b)],
            }],
        };
        assert_eq!(player.perform(a, &action, 1.0).step, Step::Screen);
        assert_eq!(player.current, b);
    }

    #[test]
    fn conditionals_stop_at_the_depth_cap() {
        let (doc, a, b) = two_frames();
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let mut action = navigate(b);
        for _ in 0..=MAX_ACTION_DEPTH {
            action = Action::Conditional {
                blocks: vec![ConditionalBlock {
                    condition: None,
                    actions: vec![action],
                }],
            };
        }
        assert_eq!(player.perform(a, &action, 1.0).step, Step::None);
        assert_eq!(player.current, a);
    }

    #[test]
    fn an_open_url_keeps_only_openable_links() {
        let (doc, a, _b) = two_frames();
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let open = Action::OpenUrl {
            url: "https://example.com".into(),
            new_tab: true,
        };
        assert_eq!(
            player.perform(a, &open, 1.0).links,
            [Link {
                url: "https://example.com".into(),
                new_tab: true,
                asked: false,
            }]
        );
        let refused = Action::OpenUrl {
            url: "not a url".into(),
            new_tab: false,
        };
        assert!(player.perform(a, &refused, 1.0).links.is_empty());
    }

    #[test]
    fn actions_the_model_cannot_run_are_deferred() {
        let (doc, a, _b) = two_frames();
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let run = player.perform(a, &Action::CloseOverlay, 1.0);
        assert_eq!(run.step, Step::None);
        assert_eq!(
            run.deferred,
            [Deferred {
                node: a,
                action: Action::CloseOverlay,
            }]
        );
        let video = Action::Video {
            dest: a,
            op: VideoOp::Play,
            secs: 0.0,
        };
        assert_eq!(player.perform(a, &video, 1.0).deferred[0].action, video);
    }

    #[test]
    fn a_link_is_the_viewers_only_from_direct_input() {
        let (doc, a, _b) = two_frames();
        let open = Action::OpenUrl {
            url: "https://example.com".into(),
            new_tab: true,
        };
        let doc = with_interaction(&doc, a, interaction(Trigger::OnClick, vec![open.clone()]));
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        assert!(player.fire(a, 0, 1.0, Origin::Input).links[0].asked);
        assert!(!player.fire(a, 0, 2.0, Origin::Timer).links[0].asked);
    }

    #[test]
    fn a_hover_does_not_ask_for_its_link() {
        let (doc, a, _b) = two_frames();
        let open = Action::OpenUrl {
            url: "https://example.com".into(),
            new_tab: true,
        };
        let doc = with_interaction(&doc, a, interaction(Trigger::OnHover, vec![open]));
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        assert!(!player.fire(a, 0, 1.0, Origin::Input).links[0].asked);
    }

    #[test]
    fn a_fired_transition_is_recorded() {
        let (doc, a, b) = two_frames();
        let mut it = interaction(Trigger::OnClick, vec![navigate(b)]);
        it.duration_ms = 200;
        let doc = with_interaction(&doc, a, it);
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        assert_eq!(player.fire(a, 0, 1.0, Origin::Input).step, Step::Screen);
        let anim = player.anim.expect("a transition is in flight");
        assert_eq!(anim.from, a);
        assert_eq!(anim.started, 1.0);
        assert!((anim.duration - 0.2).abs() < 1e-9);
    }
}
