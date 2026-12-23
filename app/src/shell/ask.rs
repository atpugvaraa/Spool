//! The chat box at the foot of the canvas: ask for a change to the design in plain words.
//!
//! An agent the person already has (`crate::agents`) does the work, on a Loki branch of its own,
//! so the open design is never touched and every answer that changed something can be looked at
//! beside it before it is merged. Going on in the same chat goes on with the same branch.

use std::path::PathBuf;
use std::time::Duration;

use gpui::prelude::*;
use gpui::{
    deferred, div, px, rgb, Context, Entity, FontWeight, ScrollHandle, Subscription, Window,
};
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use gpui_component::Disableable as _;
use spool_loki::{About, PointId};

use super::{to_project, AppShell};
use crate::agents::{self, Agent, News, Run};
use crate::engine::ui::{self, Tone};
use crate::theme;

/// How often a working agent is listened to.
const EVERY: Duration = Duration::from_millis(150);

enum Turn {
    Asked(String),
    /// `changed` is the engine's id for the branch, when there is something to look at.
    Answered {
        text: String,
        changed: Option<String>,
    },
    Trouble(String),
}

/// The branch a chat works on.
struct Place {
    branch: String,
    folder: PathBuf,
    /// Its newest save point when it was last looked at.
    tip: PointId,
}

pub(super) struct Ask {
    agents: Vec<Agent>,
    /// Which of `agents` is asked.
    agent: usize,
    choosing: bool,
    /// The text being written, from the first time the box is drawn.
    field: Option<(Entity<TextareaState>, Subscription)>,
    turns: Vec<Turn>,
    scroll: ScrollHandle,
    place: Option<Place>,
    conversation: Option<String>,
    run: Option<Run>,
    changing: bool,
    /// The design had nothing in it when it was asked about.
    blank: bool,
    /// The agent stopped at something it may not do, and whether it was told to go on without.
    refused: bool,
    told: bool,
    /// The conversation is put away, to see the design behind it.
    folded: bool,
}

impl Ask {
    pub(super) fn new() -> Self {
        Self {
            // A test never starts a real agent.
            agents: if cfg!(test) {
                Vec::new()
            } else {
                agents::installed()
            },
            agent: 0,
            choosing: false,
            field: None,
            turns: Vec::new(),
            scroll: ScrollHandle::new(),
            place: None,
            conversation: None,
            run: None,
            changing: false,
            blank: false,
            refused: false,
            told: false,
            folded: false,
        }
    }

    /// Forget the chat. What it made stays on its branch.
    pub(super) fn start_over(&mut self) {
        self.run = None;
        self.place = None;
        self.conversation = None;
        self.changing = false;
        self.turns.clear();
    }

    /// Stop the agent, if one is working.
    pub(super) fn stop(&mut self) {
        self.run = None;
    }

    fn add(&mut self, turn: Turn) {
        self.folded = false;
        self.turns.push(turn);
        self.scroll.scroll_to_bottom();
    }
}

impl AppShell {
    /// Make the field, which needs the window. Return sends and Shift+Return starts a line.
    pub(super) fn ready_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ask.field.is_some() {
            return;
        }
        let field = cx.new(|cx| {
            let state = TextareaState::new(window, cx).auto_grow(1, 6);
            state.placeholder("Describe a change to this design")
        });
        field.update(cx, |field, cx| field.set_submit_on_enter(true, cx));
        ui::register_field(&gpui::Focusable::focus_handle(field.read(cx), cx));
        let events = cx.subscribe_in(&field, window, |shell, _, event, window, cx| match event {
            InputEvent::PressEnter { shift: false, .. } => shell.send_ask(window, cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        self.ask.field = Some((field, events));
    }

    fn send_ask(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((field, _)) = self.ask.field.as_ref() else {
            return;
        };
        let request = field.read(cx).value().trim().to_owned();
        if request.is_empty() || self.ask.run.is_some() {
            return;
        }
        field.update(cx, |field, cx| field.set_value("", window, cx));
        self.ask.choosing = false;
        // Before the request is in the chat: another project opening starts the chat over. Without
        // an agent there is no reason to make one.
        let ready = match self.ask.agents.is_empty() {
            true => Ok(()),
            false => self.ready_project(cx),
        };
        self.ask.add(Turn::Asked(request.clone()));
        match ready.and_then(|()| self.start_ask(&request)) {
            Ok(run) => {
                self.ask.changing = false;
                self.ask.refused = false;
                self.ask.told = false;
                self.ask.run = Some(run);
                self.listen_to_agent(cx);
            }
            Err(why) => self.ask.add(Turn::Trouble(why)),
        }
        cx.notify();
    }

    fn start_ask(&mut self, request: &str) -> Result<Run, String> {
        let agent = self.ask.agents.get(self.ask.agent).cloned().ok_or(
            "No agent was found on this computer. Install Claude Code, Codex or Antigravity, \
             then open Spool again.",
        )?;
        // What was merged just now has to be known below.
        self.keep(&About::automatic())
            .map_err(|error| format!("The design could not be saved first: {error:?}"))?;
        self.ask.blank = self
            .project_design()
            .is_some_and(|doc| to_project::is_blank(&doc));
        // Merged or put away: what comes next starts from the design as it is now.
        let place = self.ask.place.as_ref();
        if place.is_some_and(|place| !self.is_growing(&place.branch)) {
            self.ask.place = None;
            self.ask.conversation = None;
        }
        if self.ask.place.is_none() {
            let (work, tip) = self.start_work(request, agent.name)?;
            self.ask.place = Some(Place {
                branch: work.branch,
                folder: work.folder,
                tip,
            });
        }
        let place = self.ask.place.as_ref().ok_or("The branch is gone.")?;
        let mut text = String::new();
        if self.ask.conversation.is_none() {
            text = agents::rules();
            text.push_str("\nThe person asks:\n");
        }
        text.push_str(request);
        let selected = self.selected_names();
        if !selected.is_empty() {
            text.push_str(&format!("\n\n(Selected now: {})", selected.join(", ")));
        }
        let run = agent.ask(&text, &place.folder, self.ask.conversation.as_deref());
        run.map_err(|error| format!("{} could not be started: {error}", agent.name))
    }

    /// The layers selected in the project, by name, so "this button" means something.
    fn selected_names(&self) -> Vec<String> {
        let session = self.session.borrow();
        let front = session.ds().ok();
        if front.is_none_or(|front| Some(front.uid) != self.project_document) {
            return Vec::new();
        }
        let Ok(doc) = session.doc() else {
            return Vec::new();
        };
        let ids = session.selection();
        let names = ids.iter().filter_map(|id| doc.node(*id));
        names.map(|node| format!("“{}”", node.name)).collect()
    }

    fn listen_to_agent(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(EVERY).await;
            let more = this.update(cx, |shell, cx| {
                let news = shell.ask.run.as_ref().map(Run::news);
                for news in news.into_iter().flatten() {
                    shell.hear(news, cx);
                }
                shell.ask.run.is_some()
            });
            if !more.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        match news {
            News::Conversation(id) => self.ask.conversation = Some(id),
            News::Changing => self.ask.changing = true,
            News::Said(text) => {
                // Some agents also say what they are about to do. The last word is the answer.
                if matches!(self.ask.turns.last(), Some(Turn::Answered { .. })) {
                    self.ask.turns.pop();
                }
                self.ask.add(Turn::Answered {
                    text,
                    changed: None,
                });
            }
            News::Failed(why) => {
                let agent = self.ask.agents.get(self.ask.agent);
                let (name, command) =
                    agent.map_or(("The agent", ""), |agent| (agent.name, agent.command));
                self.ask.add(Turn::Trouble(format!(
                    "{name} could not finish: {why}\nIf it is a sign-in problem, run “{command}” \
                     in a terminal, sign in there and ask again."
                )));
            }
            News::Saying(_) => {}
            News::Refused => self.ask.refused = true,
            News::Over => {
                self.ask.run = None;
                if std::mem::take(&mut self.ask.refused) {
                    if !std::mem::replace(&mut self.ask.told, true) && self.go_on() {
                        cx.notify();
                        return;
                    }
                    self.ask.add(Turn::Trouble(
                        "It wanted to run a program on your computer, which Spool does not \
                         allow, and stopped there. Ask again, or with another agent."
                            .to_owned(),
                    ));
                }
                self.look_at_work(cx);
            }
        }
        cx.notify();
    }

    /// Have the agent go on where it stopped. The clock that listens to it is still running.
    fn go_on(&mut self) -> bool {
        let agent = self.ask.agents.get(self.ask.agent);
        let parts = agent.zip(self.ask.place.as_ref());
        let Some(((agent, place), conversation)) = parts.zip(self.ask.conversation.as_deref())
        else {
            return false;
        };
        let run = agent.ask(agents::GO_ON, &place.folder, Some(conversation));
        self.ask.run = run.ok();
        self.ask.run.is_some()
    }

    /// Bring in what the agent changed, and offer to show it under its answer.
    ///
    /// On a blank page there is nothing to look at it beside, so it goes straight onto the canvas.
    fn look_at_work(&mut self, cx: &mut Context<Self>) {
        let place = self.ask.place.as_ref();
        let Some((branch, tip)) = place.map(|place| (place.branch.clone(), place.tip.clone()))
        else {
            return;
        };
        match self.finish_work(&branch, &tip) {
            Ok(None) => self.say_if_silent("It finished without changing the design."),
            Ok(Some((id, tip))) => {
                self.say_if_silent("Done.");
                if let Some(place) = self.ask.place.as_mut() {
                    place.tip = tip;
                }
                if self.ask.blank && self.put_on_canvas(&id, cx) {
                    return;
                }
                let last = self.ask.turns.last_mut();
                if let Some(Turn::Answered { changed, .. }) = last {
                    *changed = Some(id);
                }
            }
            Err(why) => self.ask.add(Turn::Trouble(why)),
        }
    }

    /// An answer of no words still gets one.
    fn say_if_silent(&mut self, words: &str) {
        if let Some(Turn::Answered { text, .. }) = self.ask.turns.last_mut() {
            if text.is_empty() {
                words.clone_into(text);
            }
        }
    }

    /// Merge the branch into the open design and show all of it.
    fn put_on_canvas(&mut self, branch: &str, cx: &mut Context<Self>) -> bool {
        let params = serde_json::json!({ "id": branch, "resolutions": {} });
        let merged = self.session.borrow_mut().execute("branch.merge", &params);
        if let Err(error) = merged {
            eprintln!("spool_ask could not merge onto a blank page: {error}");
            return false;
        }
        if let Err(error) = self.keep(&About::automatic()) {
            self.save_status = Some((format!("Not saved: {error:?}").into(), true));
        }
        self.engine_canvas.update(cx, |canvas, cx| {
            canvas.fit_on_next_paint();
            cx.notify();
        });
        self.engine_layers.update(cx, |_, cx| cx.notify());
        true
    }

    fn project_design(&self) -> Option<std::sync::Arc<figcraft_doc::Document>> {
        let session = self.session.borrow();
        let mut tabs = session.docs.iter();
        let tab = tabs.find(|tab| Some(tab.uid) == self.project_document)?;
        Some(std::sync::Arc::clone(tab.document_itself()))
    }

    /// The chat box, over the foot of the canvas and above the toolbar.
    pub(super) fn ask_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::tokens_now();
        let ask = &self.ask;
        let working = ask.run.is_some();
        let agent = ask.agents.get(ask.agent);
        let field = ask.field.as_ref().map(|(field, _)| field);
        let empty = field.is_none_or(|field| field.read(cx).value().trim().is_empty());
        let picker = div()
            .relative()
            .child(
                div()
                    .id("ask-agent")
                    .debug_selector(|| "ask-agent".to_owned())
                    .role(gpui::Role::Button)
                    .aria_label("Agent")
                    .aria_expanded(ask.choosing)
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(5.0))
                    .text_xs()
                    .text_color(rgb(t.text_secondary))
                    .hover(|style| style.bg(rgb(t.hover)))
                    .child(agent.map_or("No agent found".to_owned(), |agent| {
                        format!("{} ▾", agent.name)
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        // A chat stays with the agent it was started with.
                        this.ask.choosing = !this.ask.choosing && this.ask.turns.is_empty();
                        cx.notify();
                    })),
            )
            .children(ask.choosing.then(|| {
                let rows = ask.agents.iter().enumerate().map(|(index, agent)| {
                    div()
                        .id(agent.name)
                        .role(gpui::Role::MenuItem)
                        .aria_label(agent.name)
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(5.0))
                        .text_xs()
                        .when(index == ask.agent, |row| row.bg(rgb(t.field)))
                        .hover(|style| style.bg(rgb(t.hover)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ask.agent = index;
                            this.ask.choosing = false;
                            cx.notify();
                        }))
                        .child(agent.name)
                });
                deferred(
                    div()
                        .absolute()
                        .bottom(px(30.0))
                        .left_0()
                        .w(px(160.0))
                        .p_1()
                        .occlude()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.ask.choosing = false;
                            cx.notify();
                        }))
                        .rounded_lg()
                        .bg(rgb(t.panel))
                        .border_1()
                        .border_color(rgb(t.border))
                        .shadow_lg()
                        .children(rows),
                )
            }));
        let new_chat = (!ask.turns.is_empty() && !working).then(|| {
            ui::button("ask-new", "New chat", Tone::Quiet).on_click(cx.listener(
                |this, _, _, cx| {
                    this.ask.start_over();
                    cx.notify();
                },
            ))
        });
        let fold = (!ask.turns.is_empty()).then(|| {
            let label = if ask.folded { "Show chat" } else { "Hide chat" };
            ui::button("ask-fold", label, Tone::Quiet).on_click(cx.listener(|this, _, _, cx| {
                this.ask.folded = !this.ask.folded;
                cx.notify();
            }))
        });
        let send = if working {
            ui::button("ask-stop", "Stop", Tone::Quiet).on_click(cx.listener(|this, _, _, cx| {
                this.ask.stop();
                this.ask.add(Turn::Trouble("Stopped.".to_owned()));
                this.look_at_work(cx);
                cx.notify();
            }))
        } else {
            ui::button("ask-send", "Send", Tone::Primary)
                .disabled(empty)
                .on_click(cx.listener(|this, _, window, cx| this.send_ask(window, cx)))
        };
        div()
            .absolute()
            .left_0()
            .right_0()
            // Above the toolbar.
            .bottom(px(72.0))
            .px(px(12.0))
            .flex()
            .justify_center()
            .child(
                div()
                    .debug_selector(|| "ask-box".to_owned())
                    .occlude()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .max_w(px(560.0))
                    .rounded(px(14.0))
                    .bg(rgb(t.panel))
                    .border_1()
                    .border_color(rgb(t.border))
                    .shadow_lg()
                    .text_color(rgb(t.text))
                    .children((!ask.turns.is_empty() && !ask.folded).then(|| self.ask_turns(cx)))
                    .child(
                        div()
                            .debug_selector(|| "ask-field".to_owned())
                            .px(px(6.0))
                            .pt(px(6.0))
                            .children(field.map(|field| Textarea::new(field).appearance(false))),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .p(px(8.0))
                            .child(picker)
                            .child(div().flex_1())
                            .children(fold)
                            .children(new_chat)
                            .child(send),
                    ),
            )
    }

    fn ask_turns(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::tokens_now();
        let ask = &self.ask;
        let turns = ask.turns.iter().enumerate().map(|(index, turn)| {
            let row = div().w_full().flex().flex_col().gap_1().text_sm();
            match turn {
                Turn::Asked(text) => row.items_end().child(
                    div()
                        .max_w(px(420.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(10.0))
                        .bg(rgb(t.field))
                        .child(text.clone()),
                ),
                Turn::Answered { text, changed } => {
                    row.items_start()
                        .child(text.clone())
                        .children(changed.clone().map(|id| {
                            ui::button(format!("ask-see-{index}"), "See the change", Tone::Primary)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.review_branch(&serde_json::json!({ "id": id }), cx);
                                }))
                        }))
                }
                Turn::Trouble(why) => row
                    .debug_selector(|| "ask-trouble".to_owned())
                    .text_color(rgb(t.text_secondary))
                    .child(why.clone()),
            }
        });
        let doing = ask.run.is_some().then(|| {
            let doing = if ask.changing {
                "Changing the design…"
            } else {
                "Looking at the design…"
            };
            div()
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(t.text_secondary))
                .child(doing)
        });
        div()
            .id("ask-turns")
            .flex()
            .flex_col()
            .gap_3()
            .p(px(12.0))
            .max_h(px(260.0))
            .overflow_y_scroll()
            .track_scroll(&ask.scroll)
            .border_b_1()
            .border_color(rgb(t.border))
            .children(turns)
            .children(doing)
    }
}

#[cfg(test)]
impl AppShell {
    /// Ask with an agent that is `program`, for the window tests.
    pub(crate) fn test_project_root(&self) -> Option<PathBuf> {
        self.project_root.clone()
    }

    pub(crate) fn test_agent(&mut self, agent: Agent) {
        self.ask.agents = vec![agent];
    }

    /// Hear everything the agent has to say, without the clock.
    pub(crate) fn test_hear(&mut self, cx: &mut Context<Self>) {
        for _ in 0..500 {
            let Some(news) = self.ask.run.as_ref().map(Run::news) else {
                break;
            };
            for news in news {
                self.hear(news, cx);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
