//! Present input: the keys the presentation takes, and how long it holds them.
//!
//! Ported from figcraft's `ui-egui/src/present/input.rs`, model only: this unit owns what a
//! key press does to the player, not the pointer, the wheel or the window that delivers it.
//!
//! What runs here:
//!
//! - [`find_key`] / [`owns_key`] answer whether a layer of the screen has a key or gamepad
//!   press or release on a key, so a key the prototype uses can be kept from the editor's
//!   shortcuts.
//! - [`KeyInput`] queues presses and releases in the order they happened and plays them:
//!   [`KeyInput::play`] runs key press triggers as their key goes down, waits out the hold
//!   times of key press triggers ([`KeyInput::next_hold`]), and runs the longest key release
//!   the key was held long enough for when it comes back up.
//! - [`step_frames`] steps through the flow's top-level frames with the arrows (Space and N
//!   go forward), when the prototype does not use the key.
//! - [`player_key`] runs the player's own keys: R restarts, Z cycles the scale in the window.
//!
//! Declared, not ported in this unit: the pointer (press, drag, release, hover, click targets),
//! the wheel and its coast, touch and pinch, drag-scroll and rubber banding, overlays and their
//! temporary "while hovering / pressing" reverts, widget clicks and field editing, and the
//! GPUI layer that turns window events into the [`KeyEvent`]s this unit plays. [`fire`] runs
//! one interaction on the player; the player will grow that method itself.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the presenter wires this slice in with its input unit"
    )
)]

use figcraft_doc::proto::{Interaction, KeyMods};
use figcraft_doc::{Document, NodeId};

use super::present::Presenter;
use super::present_chrome::{BarAction, ChromeAction, NavAction};
use super::present_player::{Anim, Motion, PresentPlayer};

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

/// Some slack for the player's clock adding up frame times (seconds).
pub const HOLD_SLACK: f64 = 1e-6;

// ---------------------------------------------------------------------------
// Queries
// ---------------------------------------------------------------------------

/// The first interaction on a layer of `root` (in layer order) that `want` takes.
pub fn find_key(
    doc: &Document,
    root: NodeId,
    want: impl Fn(&Interaction) -> bool,
) -> Option<(NodeId, usize)> {
    doc.subtree(root).into_iter().find_map(|id| {
        doc.node(id)?
            .interactions
            .iter()
            .position(&want)
            .map(|k| (id, k))
    })
}

/// Whether a layer of `root` has a key/gamepad press or release on `name` pressed with `mods`.
pub fn owns_key(doc: &Document, root: NodeId, name: &str, mods: KeyMods) -> bool {
    find_key(doc, root, |it| {
        it.trigger.fires_on_key(name, mods) || it.trigger.fires_on_key_release(name, mods)
    })
    .is_some()
}

// ---------------------------------------------------------------------------
// The events
// ---------------------------------------------------------------------------

/// A key or controller button held down.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    /// The prototype's name for it (`ArrowRight`, `Space`, `K`, `Gamepad A`).
    pub name: String,
    /// The keyboard key, when a key drove it (a controller button has none).
    pub key: Option<String>,
    /// The modifiers held as it went down.
    pub mods: KeyMods,
    /// When it went down, in seconds.
    pub since: f64,
    /// The hold-time interactions it already fired, as (layer, index).
    pub fired: Vec<(NodeId, usize)>,
    /// Whether the prototype has a press or release on it: the editor's keys are let go of
    /// silently.
    pub owned: bool,
}

/// A key or controller button going down or up, waiting its turn.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyEvent {
    /// The prototype's name for it.
    pub name: String,
    /// The keyboard key and its modifiers, when a key drove it.
    pub key: Option<(String, KeyMods)>,
    /// Going down (else coming up).
    pub down: bool,
    /// When it happened, in seconds.
    pub at: f64,
    /// The prototype took it as it arrived: it plays on whatever shows when its turn comes.
    pub claimed: bool,
}

// ---------------------------------------------------------------------------
// The key input
// ---------------------------------------------------------------------------

/// The keys the presentation holds and the presses waiting their turn, in the order they went
/// down and up.
///
/// The presenter keeps one of these beside its player: [`KeyInput::play`] runs it each frame.
#[derive(Debug, Default)]
pub struct KeyInput {
    held: Vec<Held>,
    queue: Vec<KeyEvent>,
}

impl KeyInput {
    /// What is held down.
    pub fn held(&self) -> &[Held] {
        &self.held
    }

    /// What waits its turn.
    pub fn queue(&self) -> &[KeyEvent] {
        &self.queue
    }

    /// Queue a press or release.
    pub fn push(&mut self, event: KeyEvent) {
        self.queue.push(event);
    }

    /// Forget everything (the window lost its focus).
    pub fn clear(&mut self) {
        self.held.clear();
        self.queue.clear();
    }

    /// Keep only controller buttons: the player stopped taking the keyboard, so its keys are
    /// let go of without playing their releases and their hold times cancel.
    pub fn forget_held_keys(&mut self) {
        self.held.retain(|h| h.key.is_none());
        self.queue.retain(|e| e.key.is_none());
    }

    /// Mark the queued presses the prototype has a press or release on as its own, so they
    /// play on whatever shows when their turn comes, and the held ones stay its own for the
    /// whole hold. The decision is the one the prototype keeps: an event left to the editor
    /// never plays.
    pub fn claim_keys(&mut self, doc: &Document, root: NodeId) {
        let owned_down = |e: &KeyEvent| {
            e.down
                && (e.claimed
                    || e.key
                        .as_ref()
                        .is_some_and(|(k, m)| owns_key(doc, root, k, *m)))
        };
        let owned: Vec<String> = self
            .held
            .iter()
            .filter(|h| h.owned)
            .filter_map(|h| h.key.clone())
            .chain(
                self.queue
                    .iter()
                    .filter(|e| owned_down(e))
                    .filter_map(|e| e.key.as_ref().map(|(k, _)| k.clone())),
            )
            .collect();
        for e in self.queue.iter_mut() {
            if let Some((key, _)) = &e.key {
                if owned.contains(key) {
                    e.claimed = true;
                }
            }
        }
    }

    /// The soonest key/gamepad press with a hold time that a held key hasn't fired yet: which
    /// held key, the layer and interaction, and how long until it is due (seconds; 0 or less:
    /// due). A key that went down as the editor's never times a hold, even on a frame that
    /// binds it.
    pub fn next_hold(
        &self,
        doc: &Document,
        root: NodeId,
        now: f64,
    ) -> Option<(usize, NodeId, usize, f64)> {
        if !self.held.iter().any(|h| h.owned) {
            return None;
        }
        let layers = doc.subtree(root);
        let mut best: Option<(usize, NodeId, usize, f64)> = None;
        for (i, h) in self.held.iter().enumerate().filter(|(_, h)| h.owned) {
            for &id in &layers {
                for (k, it) in doc
                    .node(id)
                    .map_or(&[][..], |n| &n.interactions[..])
                    .iter()
                    .enumerate()
                {
                    let hold = it.hold_secs();
                    if hold > 0.0
                        && it.trigger.fires_on_key(&h.name, h.mods)
                        && !h.fired.contains(&(id, k))
                    {
                        let due = h.since + hold - now;
                        if best.is_none_or(|b| due < b.3) {
                            best = Some((i, id, k, due));
                        }
                    }
                }
            }
        }
        best
    }

    /// Play the queued events in order, then the hold times: a key/gamepad press whose key has
    /// been held its hold time fires (each once per press; letting go sooner cancels it). A
    /// hold that ran out before an event fires first, even when that event lets its key go.
    /// True when one fired: the events after it wait for the next frame, played on what shows
    /// then and timed from when they happened.
    pub fn play(&mut self, player: &mut PresentPlayer, root: NodeId, now: f64) -> bool {
        while let Some(at) = self.queue.first().map(|e| e.at) {
            if self.fire_due_hold(player, root, at, now) {
                return true;
            }
            let e = self.queue.remove(0);
            // A key left to the editor as it arrived, on an earlier frame: the editor has had it.
            if !e.claimed && e.at != now {
                continue;
            }
            if !e.down {
                if self.key_up(player, root, &e.name, e.at, now) {
                    return true;
                }
                continue;
            }
            let mods = e.key.as_ref().map_or(KeyMods::default(), |(_, m)| *m);
            let key = e.key.as_ref().map(|(k, _)| k.as_str());
            let (fired, _used) = self.key_down(player, root, &e.name, key, mods, e.at);
            // Whose it is was decided as it arrived: a claimed key is the prototype's for the
            // whole hold, wherever it plays (a controller button always is).
            if e.claimed {
                if let Some(h) = self.held.last_mut() {
                    h.owned = true;
                }
            }
            if fired {
                return true;
            }
        }
        self.fire_due_hold(player, root, now, now)
    }

    /// Fires the soonest hold whose time ran out by `at` (and that its held key hasn't fired
    /// yet). True when one fired.
    fn fire_due_hold(
        &mut self,
        player: &mut PresentPlayer,
        root: NodeId,
        at: f64,
        now: f64,
    ) -> bool {
        let Some((i, id, k, due)) = player.doc().and_then(|doc| self.next_hold(doc, root, at))
        else {
            return false;
        };
        if due > HOLD_SLACK {
            return false;
        }
        self.held[i].fired.push((id, k));
        fire(player, id, k, now)
    }

    /// The key or controller button `name` went down with `mods`: it is held from now, for
    /// hold times and its release, and a key/gamepad press on it without a hold time fires.
    /// Returns whether that fired, and whether the prototype has a press or release on it.
    fn key_down(
        &mut self,
        player: &mut PresentPlayer,
        root: NodeId,
        name: &str,
        key: Option<&str>,
        mods: KeyMods,
        now: f64,
    ) -> (bool, bool) {
        let used = player
            .doc()
            .is_some_and(|doc| owns_key(doc, root, name, mods));
        self.held.retain(|h| h.name != name);
        self.held.push(Held {
            name: name.to_owned(),
            key: key.map(str::to_owned),
            mods,
            since: now,
            fired: Vec::new(),
            owned: used,
        });
        let now_one = player.doc().and_then(|doc| {
            find_key(doc, root, |it| {
                it.hold_secs() <= 0.0 && it.trigger.fires_on_key(name, mods)
            })
        });
        (
            now_one.is_some_and(|(id, k)| fire(player, id, k, now)),
            used,
        )
    }

    /// The held key or controller button `name` came back up at `at`: of the key/gamepad
    /// releases on it that it was held long enough for, the one asking the longest hold fires
    /// (so a long hold doesn't also play a short one's). One the player didn't see go down, or
    /// that went down as the editor's, is let go of silently. True when one fired.
    fn key_up(
        &mut self,
        player: &mut PresentPlayer,
        root: NodeId,
        name: &str,
        at: f64,
        now: f64,
    ) -> bool {
        let Some(i) = self.held.iter().position(|h| h.name == name) else {
            return false;
        };
        let h = self.held.remove(i);
        if !h.owned {
            return false;
        }
        let held_for = at - h.since + HOLD_SLACK;
        let best = player.doc().and_then(|doc| {
            let mut best: Option<(NodeId, usize, f64)> = None;
            for id in doc.subtree(root) {
                for (k, it) in doc
                    .node(id)
                    .map_or(&[][..], |n| &n.interactions[..])
                    .iter()
                    .enumerate()
                {
                    let hold = it.hold_secs();
                    if hold <= held_for
                        && it.trigger.fires_on_key_release(&h.name, h.mods)
                        && best.is_none_or(|b| hold > b.2)
                    {
                        best = Some((id, k, hold));
                    }
                }
            }
            best
        });
        best.is_some_and(|(id, k, _)| fire(player, id, k, now))
    }
}

/// Run the interaction at `(id, k)` on the player: its actions, and the transition it starts.
///
/// The player keeps its own `run` private; this repeats its few lines until the player grows a
/// way to fire one interaction by index.
pub fn fire(player: &mut PresentPlayer, id: NodeId, k: usize, now: f64) -> bool {
    let Some(interaction) = player
        .doc()
        .and_then(|doc| doc.node(id))
        .and_then(|node| node.interactions.get(k))
        .cloned()
    else {
        return false;
    };
    let from = player.current;
    let motion = Motion {
        transition: interaction.transition,
        dur: f64::from(interaction.duration_ms) / 1000.0,
        easing: interaction.easing,
    };
    for action in &interaction.actions {
        player.step(id, action, motion, now);
    }
    let duration = motion.dur;
    if duration > 0.0 && player.current != from {
        player.anim = Some(Anim {
            from,
            started: now,
            duration,
        });
    }
    true
}

// ---------------------------------------------------------------------------
// The player's keys
// ---------------------------------------------------------------------------

/// Where the presentation plays: the preview pane always fits, the window has size options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// The preview pane beside the editor.
    Pane,
    /// The presentation in the window.
    Window,
}

/// The player's own keys, when the prototype doesn't use them: R restarts, Z cycles the
/// window presentation's size options. True when `key` was used.
pub fn player_key(
    presenter: &mut Presenter,
    key: &str,
    mods: KeyMods,
    surface: Surface,
    now: f64,
) -> bool {
    if mods != KeyMods::default() {
        return false;
    }
    match key {
        "R" => {
            presenter.chrome(ChromeAction::Bar(BarAction::Restart), now);
            true
        }
        // (A responsive frame filling the window has no size options; that call is the
        // layout's, so a pane never cycles and the window does.)
        "Z" if surface == Surface::Window => {
            presenter.cycle_scale();
            true
        }
        _ => false,
    }
}

/// The arrows (and Space or N forward) step through the flow's frames when nothing else uses
/// them. True when `key` stepped.
pub fn step_frames(presenter: &mut Presenter, key: &str, mods: KeyMods, now: f64) -> bool {
    let forward = match key {
        "ArrowRight" => Some(true),
        "Space" | "N" if mods == KeyMods::default() => Some(true),
        "ArrowLeft" => Some(false),
        _ => None,
    };
    let Some(forward) = forward else {
        return false;
    };
    let frames = presenter.frames().to_vec();
    let Some(i) = frames.iter().position(|f| *f == presenter.current()) else {
        return false;
    };
    let next = if forward {
        frames.get(i + 1)
    } else {
        i.checked_sub(1).and_then(|j| frames.get(j))
    };
    if next.is_none() {
        return false;
    }
    presenter.chrome(
        ChromeAction::Nav(if forward {
            NavAction::Next
        } else {
            NavAction::Previous
        }),
        now,
    );
    true
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use std::sync::Arc;

    use figcraft_doc::proto::{Action, Easing, Transition, Trigger};
    use figcraft_doc::NodeKind;
    use figcraft_engine::Session;

    use super::*;
    use crate::engine::present::{Host, Presenter};
    use crate::engine::present_layout::PresentScale;

    /// A host that does nothing: these tests never leave the presentation.
    struct TestHost;

    impl Host for TestHost {
        fn exit(&self) {}

        fn open_link(&self, _url: &str) {}
    }

    /// A session's document with three sibling frames on its page.
    fn three_frames() -> (Session, Arc<Document>, NodeId, NodeId, NodeId) {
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
        (session, Arc::new(doc), a, b, c)
    }

    fn interaction(trigger: Trigger, actions: Vec<Action>, hold_ms: u32) -> Interaction {
        Interaction {
            trigger,
            actions,
            transition: Transition::Instant,
            duration_ms: 0,
            easing: Easing::Linear,
            delay_ms: hold_ms,
            bound: BTreeMap::new(),
        }
    }

    fn navigate(dest: NodeId) -> Action {
        Action::Navigate {
            dest,
            preserve_scroll: false,
        }
    }

    fn press(name: &str, at: f64) -> KeyEvent {
        KeyEvent {
            name: name.to_owned(),
            key: Some((name.to_owned(), KeyMods::default())),
            down: true,
            at,
            claimed: false,
        }
    }

    fn release(name: &str, at: f64) -> KeyEvent {
        KeyEvent {
            name: name.to_owned(),
            key: Some((name.to_owned(), KeyMods::default())),
            down: false,
            at,
            claimed: false,
        }
    }

    #[test]
    fn a_key_the_prototype_binds_is_its_own() {
        let (_session, doc, a, _b, _c) = three_frames();
        let mut doc = Document::clone(&doc);
        doc.node_mut(a).unwrap().interactions.push(interaction(
            Trigger::KeyPress { key: "K".into() },
            Vec::new(),
            0,
        ));
        doc.node_mut(a).unwrap().interactions.push(interaction(
            Trigger::KeyRelease { key: "J".into() },
            Vec::new(),
            0,
        ));
        assert!(owns_key(&doc, a, "K", KeyMods::default()));
        assert!(owns_key(&doc, a, "J", KeyMods::default()));
        assert!(!owns_key(&doc, a, "L", KeyMods::default()));
        assert!(
            !owns_key(
                &doc,
                a,
                "K",
                KeyMods {
                    shift: true,
                    ..KeyMods::default()
                }
            ),
            "the modifiers held as it went down are part of the key"
        );
        assert_eq!(find_key(&doc, a, |it| it.hold_secs() > 0.0), None);
    }

    #[test]
    fn a_hold_time_waits_before_firing() {
        let (_session, doc, a, b, _c) = three_frames();
        let mut doc = Document::clone(&doc);
        doc.node_mut(a).unwrap().interactions.push(interaction(
            Trigger::KeyPress { key: "K".into() },
            vec![navigate(b)],
            100,
        ));
        let doc = Arc::new(doc);
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let mut input = KeyInput::default();
        input.push(press("K", 0.0));
        assert!(!input.play(&mut player, a, 0.0));
        assert_eq!(player.current, a);
        assert!(!input.play(&mut player, a, 0.05));
        assert_eq!(player.current, a, "the hold is not over yet");
        assert!(input.play(&mut player, a, 0.1));
        assert_eq!(player.current, b);
        assert!(
            !input.play(&mut player, a, 1.0),
            "a hold fires once per press"
        );
    }

    #[test]
    fn letting_go_before_the_hold_cancels_it() {
        let (_session, doc, a, b, _c) = three_frames();
        let mut doc = Document::clone(&doc);
        doc.node_mut(a).unwrap().interactions.push(interaction(
            Trigger::KeyPress { key: "K".into() },
            vec![navigate(b)],
            100,
        ));
        let doc = Arc::new(doc);
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let mut input = KeyInput::default();
        input.push(press("K", 0.0));
        assert!(!input.play(&mut player, a, 0.0));
        input.push(release("K", 0.05));
        assert!(!input.play(&mut player, a, 0.05));
        assert!(!input.play(&mut player, a, 1.0));
        assert_eq!(player.current, a);
    }

    #[test]
    fn a_release_fires_the_longest_hold_it_waited_out() {
        let (_session, doc, a, b, c) = three_frames();
        let mut doc = Document::clone(&doc);
        let node = doc.node_mut(a).unwrap();
        node.interactions.push(interaction(
            Trigger::KeyRelease { key: "J".into() },
            vec![navigate(b)],
            50,
        ));
        node.interactions.push(interaction(
            Trigger::KeyRelease { key: "J".into() },
            vec![navigate(c)],
            100,
        ));
        let doc = Arc::new(doc);
        let mut player = PresentPlayer::new(&doc, a, 0.0);
        let mut input = KeyInput::default();
        input.push(press("J", 0.0));
        assert!(!input.play(&mut player, a, 0.0));
        input.push(release("J", 0.08));
        assert!(input.play(&mut player, a, 0.08));
        assert_eq!(
            player.current, b,
            "the 100 ms release had not waited long enough"
        );
    }

    #[test]
    fn claiming_keeps_only_the_prototypes_keys() {
        let (_session, doc, a, _b, _c) = three_frames();
        let mut doc = Document::clone(&doc);
        doc.node_mut(a).unwrap().interactions.push(interaction(
            Trigger::KeyPress { key: "K".into() },
            Vec::new(),
            0,
        ));
        let mut input = KeyInput::default();
        input.push(press("K", 0.0));
        input.push(press("L", 0.0));
        input.claim_keys(&doc, a);
        assert_eq!(
            input.queue().iter().map(|e| e.claimed).collect::<Vec<_>>(),
            [true, false]
        );
    }

    #[test]
    fn a_presentation_steps_through_its_frames() {
        let (_session, doc, a, b, _c) = three_frames();
        let mut presenter = Presenter::start(&doc, a, 0.0, Rc::new(TestHost));
        assert!(step_frames(
            &mut presenter,
            "ArrowRight",
            KeyMods::default(),
            1.0
        ));
        assert_eq!(presenter.current(), b);
        assert!(step_frames(
            &mut presenter,
            "ArrowLeft",
            KeyMods::default(),
            2.0
        ));
        assert_eq!(presenter.current(), a);
        assert!(
            !step_frames(
                &mut presenter,
                "Space",
                KeyMods {
                    shift: true,
                    ..KeyMods::default()
                },
                3.0
            ),
            "Space with a modifier is not a step"
        );
        assert!(!step_frames(
            &mut presenter,
            "ArrowLeft",
            KeyMods::default(),
            4.0
        ));
        assert_eq!(presenter.current(), a);
    }

    #[test]
    fn the_players_keys_restart_and_cycle_the_scale() {
        let (_session, doc, a, b, _c) = three_frames();
        let mut presenter = Presenter::start(&doc, a, 0.0, Rc::new(TestHost));
        presenter.chrome(ChromeAction::Nav(NavAction::Next), 1.0);
        assert_eq!(presenter.current(), b);
        assert!(player_key(
            &mut presenter,
            "R",
            KeyMods::default(),
            Surface::Window,
            2.0
        ));
        assert_eq!(presenter.current(), a);
        assert_eq!(presenter.options().scale, PresentScale::Fit);
        assert!(player_key(
            &mut presenter,
            "Z",
            KeyMods::default(),
            Surface::Window,
            3.0
        ));
        assert_eq!(presenter.options().scale, PresentScale::FitWidth);
        assert!(!player_key(
            &mut presenter,
            "Z",
            KeyMods::default(),
            Surface::Pane,
            4.0
        ));
        assert_eq!(presenter.options().scale, PresentScale::FitWidth);
        assert!(!player_key(
            &mut presenter,
            "Z",
            KeyMods {
                cmd: true,
                ..KeyMods::default()
            },
            Surface::Window,
            5.0
        ));
    }
}
