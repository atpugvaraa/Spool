//! Values collected by a menu or Actions command before dispatching it to the engine.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/menu_input.rs`. The model is the
//! reference's: what a command asks for, the Simplify tolerance curve, and the
//! pages and frames its lists offer. The window is a GPUI element and every
//! command leaves through the host's engine.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{Document, NodeId};
use figcraft_engine::Session;
use gpui::{
    div, px, rgb, AnyElement, Context, Div, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window,
};
use serde_json::{json, Value};

use crate::theme;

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

// ═══════════════════════════════════════════════════════════════════════════
// The window
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface hosting the menu input window must be able to do.
///
/// The surface owns the engine; the window only collects the value.
pub trait MenuInputHost: Sized + 'static {
    /// Close the window.
    fn close_menu_input(&mut self, cx: &mut Context<Self>);
    /// Run the collected command through the engine. After `motion.fromStates`
    /// the surface also selects the keyed layers, opens the timeline and toasts
    /// what was keyed: it owns the answer.
    fn run_menu_input(&mut self, command: &'static str, params: Value, cx: &mut Context<Self>);
}

/// The window's own state: the value being collected, a number being typed
/// and the field's focus.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuInputState {
    /// The value being collected.
    pub input: MenuInput,
    /// The text of an open number edit, before it parses back into the model.
    number: Option<String>,
    /// The keyboard focus of the value field, made once.
    focus: Option<FocusHandle>,
    /// A focus request waiting for the next frame.
    focus_requested: bool,
}

impl MenuInputState {
    /// The state a window starts in, over a value.
    pub fn new(input: MenuInput) -> Self {
        Self {
            input,
            number: None,
            focus: None,
            focus_requested: true,
        }
    }
}

/// The shared state a surface holds for the window.
pub type MenuInputHandle = Rc<RefCell<MenuInputState>>;

/// How loud a button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    /// A secondary action.
    Quiet,
    /// The window's main action.
    Primary,
}

/// The keyboard focus of the value field, made once.
fn field_focus<T: MenuInputHost>(state: &MenuInputHandle, cx: &mut Context<T>) -> FocusHandle {
    let mut state = state.borrow_mut();
    state.focus.get_or_insert_with(|| cx.focus_handle()).clone()
}

/// Take a pending focus request, after the frame that made it.
fn focus_if_asked<T: MenuInputHost>(
    state: &MenuInputHandle,
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    let asked = std::mem::take(&mut state.borrow_mut().focus_requested);
    if !asked {
        return;
    }
    let focus = focus.clone();
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
}

/// One small text button: quiet until hovered, dimmed when it has no action.
fn button<T: MenuInputHost>(
    id: SharedString,
    label: &str,
    tone: Tone,
    on_click: Option<impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let enabled = on_click.is_some();
    let debug = id.clone();
    let mut out = div()
        .id(id)
        .debug_selector(move || debug.to_string())
        .h(px(22.0))
        .px(px(8.0))
        .rounded_md()
        .flex()
        .items_center()
        .text_xs()
        .text_color(rgb(if enabled {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_tertiary
        }))
        .bg(rgb(match tone {
            Tone::Quiet => theme::tokens_now().field,
            Tone::Primary => theme::tokens_now().selected_row,
        }))
        .child(label.to_owned());
    if let Some(on_click) = on_click {
        out = out
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |host, _, window, cx| on_click(host, window, cx)));
    }
    out
}

/// One text field: its text or its hint, and the keys it takes.
fn text_field<T: MenuInputHost>(
    id: &'static str,
    focus: &FocusHandle,
    text: &str,
    placeholder: &str,
    on_key: impl Fn(&mut T, &str, Option<&str>, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let empty = text.is_empty();
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex()
        .items_center()
        .flex_1()
        .h(px(24.0))
        .px(px(8.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .text_xs()
        .text_color(rgb(if empty {
            theme::tokens_now().text_tertiary
        } else {
            theme::tokens_now().text
        }))
        .cursor_text()
        .track_focus(focus)
        .child(if empty {
            placeholder.to_owned()
        } else {
            text.to_owned()
        })
        .on_key_down(cx.listener(move |host, event: &KeyDownEvent, _window, cx| {
            let key = event.keystroke.key.as_str();
            let typed = if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
                None
            } else {
                event
                    .keystroke
                    .key_char
                    .clone()
                    .or_else(|| (key.chars().count() == 1).then(|| key.to_owned()))
            };
            on_key(host, key, typed.as_deref(), cx);
        }))
}

/// One line of muted text.
fn label(text: &str) -> AnyElement {
    div()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text.to_owned())
        .into_any_element()
}

/// Type into or delete from the link field.
fn edit_link<T: MenuInputHost>(
    state: &MenuInputHandle,
    key: &str,
    typed: Option<&str>,
    cx: &mut Context<T>,
) {
    let mut state = state.borrow_mut();
    let MenuInput::Link(url) = &mut state.input else {
        return;
    };
    match key {
        "backspace" => {
            url.pop();
        }
        _ => match typed.filter(|typed| typed.chars().count() == 1) {
            Some(typed) => url.push_str(typed),
            None => return,
        },
    }
    cx.notify();
}

/// The number the number field shows: the edit being typed, else the model's.
fn number_shown(state: &MenuInputHandle) -> String {
    let state = state.borrow();
    if let Some(number) = &state.number {
        return number.clone();
    }
    match &state.input {
        MenuInput::Offset(offset) => format!("{offset}"),
        MenuInput::Simplify(amount) => format!("{amount}"),
        _ => String::new(),
    }
}

/// Type into the number field; a parseable edit writes back into the model.
fn edit_number<T: MenuInputHost>(
    state: &MenuInputHandle,
    key: &str,
    typed: Option<&str>,
    cx: &mut Context<T>,
) {
    let mut state = state.borrow_mut();
    let current = match &state.input {
        MenuInput::Offset(value) | MenuInput::Simplify(value) => *value,
        _ => return,
    };
    let mut buffer = state.number.clone().unwrap_or_else(|| format!("{current}"));
    match key {
        "backspace" => {
            buffer.pop();
        }
        "escape" => {
            state.number = None;
            cx.notify();
            return;
        }
        _ => match typed.filter(|typed| {
            typed
                .chars()
                .all(|c| c.is_ascii_digit() || c == '.' || c == '-')
        }) {
            Some(typed) => buffer.push_str(typed),
            None => return,
        },
    }
    if let Ok(value) = buffer.trim().parse::<f64>() {
        match &mut state.input {
            MenuInput::Offset(offset) => *offset = value.clamp(-100_000.0, 100_000.0),
            MenuInput::Simplify(amount) => {
                *amount = if value.is_finite() {
                    value.clamp(0.0, 100.0)
                } else {
                    SIMPLIFY_DEFAULT
                };
            }
            _ => {}
        }
    }
    state.number = Some(buffer);
    cx.notify();
}

/// Run the collected command and close the window.
fn run<T: MenuInputHost>(host: &mut T, command: &'static str, params: Value, cx: &mut Context<T>) {
    host.run_menu_input(command, params, cx);
    host.close_menu_input(cx);
}

/// Run what the number field collected: the offset, or the Simplify tolerance.
fn run_number<T: MenuInputHost>(host: &mut T, state: &MenuInputHandle, cx: &mut Context<T>) {
    let (command, params) = {
        let state = state.borrow();
        match &state.input {
            MenuInput::Offset(offset) => ("vector.offset", json!({ "offset": offset })),
            MenuInput::Simplify(amount) => (
                "vector.simplify",
                json!({ "tolerance": simplify_tolerance(*amount) }),
            ),
            _ => return,
        }
    };
    run(host, command, params, cx);
}

/// The window: the value the command asks for, and the button that runs it.
pub fn menu_input_dialog<T: MenuInputHost>(
    state: &MenuInputHandle,
    session: &Rc<RefCell<Session>>,
    window: &mut Window,
    cx: &mut Context<T>,
) -> AnyElement {
    let focus = field_focus(state, cx);
    focus_if_asked(state, &focus, window, cx);
    let input = state.borrow().input.clone();
    let title = input.title();
    let shown = number_shown(state);

    let body = match &input {
        MenuInput::Link(url) => {
            let state_key = Rc::clone(state);
            let key = move |host: &mut T, key: &str, typed: Option<&str>, cx: &mut Context<T>| {
                if key == "enter" {
                    let url = match &state_key.borrow().input {
                        MenuInput::Link(url) => url.trim().to_owned(),
                        _ => return,
                    };
                    if !url.is_empty() {
                        run(host, "text.link", json!({ "url": url }), cx);
                    }
                    return;
                }
                edit_link(&state_key, key, typed, cx);
            };
            let done = {
                let state = Rc::clone(state);
                move |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
                    let url = match &state.borrow().input {
                        MenuInput::Link(url) => url.trim().to_owned(),
                        _ => return,
                    };
                    if !url.is_empty() {
                        run(host, "text.link", json!({ "url": url }), cx);
                    }
                }
            };
            let ready = !url.trim().is_empty();
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(text_field(
                    "menu-input-link",
                    &focus,
                    url,
                    "https://",
                    key,
                    cx,
                ))
                .child(button(
                    "menu-input-link-done".into(),
                    "Done",
                    Tone::Primary,
                    ready.then_some(done),
                    cx,
                ))
                .into_any_element()
        }
        MenuInput::Offset(_) | MenuInput::Simplify(_) => {
            let state_key = Rc::clone(state);
            let key = move |host: &mut T, key: &str, typed: Option<&str>, cx: &mut Context<T>| {
                if key == "enter" {
                    run_number(host, &state_key, cx);
                    return;
                }
                edit_number(&state_key, key, typed, cx);
            };
            let run_click = {
                let state = Rc::clone(state);
                move |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
                    run_number(host, &state, cx)
                }
            };
            let (id, label) = match &input {
                MenuInput::Offset(_) => ("menu-input-offset", "Offset"),
                _ => ("menu-input-simplify", "Simplify"),
            };
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(text_field(id, &focus, &shown, "0", key, cx))
                .child(button(
                    SharedString::from(format!("{id}-run")),
                    label,
                    Tone::Primary,
                    Some(run_click),
                    cx,
                ))
                .into_any_element()
        }
        MenuInput::MoveToPage => {
            let pages = {
                let session = session.borrow();
                match (session.doc(), session.page()) {
                    (Ok(doc), Ok(page)) => pages_to_move(doc, page),
                    _ => Vec::new(),
                }
            };
            if pages.is_empty() {
                label("No other pages")
            } else {
                let mut list = div().flex().flex_col().gap_1();
                for (i, (id, name)) in pages.into_iter().enumerate() {
                    list = list.child(button(
                        SharedString::from(format!("menu-input-page-{i}")),
                        &name,
                        Tone::Quiet,
                        Some(
                            move |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
                                run(host, "object.moveToPage", json!({ "page": id }), cx)
                            },
                        ),
                        cx,
                    ));
                }
                list.into_any_element()
            }
        }
        MenuInput::MotionFromStates => {
            let (from, page) = {
                let session = session.borrow();
                let from = session
                    .doc()
                    .ok()
                    .and_then(|doc| state_frame(doc, &session.selection()));
                (from, session.page().ok())
            };
            let frames = match (from, page) {
                (Some(from), Some(page)) => session
                    .borrow()
                    .doc()
                    .map_or_else(|_| Vec::new(), |doc| frames_to_animate(doc, page, from)),
                _ => Vec::new(),
            };
            match from {
                Some(from) => {
                    let empty = frames.is_empty();
                    let mut list = div()
                        .id("menu-input-motion")
                        .debug_selector(|| "menu-input-motion".to_owned())
                        .flex()
                        .flex_col()
                        .gap_1()
                        .max_h(px(320.0))
                        .overflow_y_scroll()
                        .child(label("Animate the selected frame's layers to the frame:"));
                    for (i, (id, name)) in frames.into_iter().enumerate() {
                        list = list.child(button(
                            SharedString::from(format!("menu-input-frame-{i}")),
                            &name,
                            Tone::Quiet,
                            Some(
                                move |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
                                    run(
                                        host,
                                        "motion.fromStates",
                                        json!({ "from": from, "to": id }),
                                        cx,
                                    )
                                },
                            ),
                            cx,
                        ));
                    }
                    if empty {
                        list = list.child(label("No other frames on this page"));
                    }
                    list.into_any_element()
                }
                None => div()
                    .id("menu-input-motion-hint")
                    .debug_selector(|| "menu-input-motion-hint".to_owned())
                    .child(label("Select the frame to animate from"))
                    .into_any_element(),
            }
        }
    };

    div()
        .id("menu-input-window")
        .debug_selector(|| "menu-input-window".to_owned())
        .flex()
        .flex_col()
        .w(px(320.0))
        .gap(px(8.0))
        .p(px(14.0))
        .rounded_lg()
        .bg(rgb(theme::tokens_now().panel))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child(title),
        )
        .child(body)
        .into_any_element()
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

    // ── The window, in a real window ─────────────────────────────────────────

    use gpui::{point, size, Entity, Modifiers, Render, VisualTestContext};

    /// A surface for the window to live on: it draws it and remembers what it
    /// was asked to do.
    struct Host {
        state: MenuInputHandle,
        session: Rc<RefCell<Session>>,
        asked: Rc<RefCell<Vec<(&'static str, Value)>>>,
        closed: Rc<RefCell<bool>>,
    }

    impl Host {
        fn new(input: MenuInput) -> Self {
            Self {
                state: Rc::new(RefCell::new(MenuInputState::new(input))),
                session: Rc::new(RefCell::new(Session::new())),
                asked: Rc::new(RefCell::new(Vec::new())),
                closed: Rc::new(RefCell::new(false)),
            }
        }
    }

    impl MenuInputHost for Host {
        fn close_menu_input(&mut self, cx: &mut Context<Self>) {
            *self.closed.borrow_mut() = true;
            cx.notify();
        }

        fn run_menu_input(&mut self, command: &'static str, params: Value, cx: &mut Context<Self>) {
            self.asked.borrow_mut().push((command, params));
            cx.notify();
        }
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            menu_input_dialog(&self.state, &self.session, window, cx)
        }
    }

    /// Draw the window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(400.0), px(500.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// Click an element the window draws.
    fn click(window: &mut VisualTestContext, selector: &'static str) {
        let bounds = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the window draws {selector}"));
        window.simulate_click(bounds.center(), Modifiers::none());
        window.run_until_parked();
    }

    /// One keystroke at whatever has the focus.
    fn press(window: &mut VisualTestContext, key: &str) {
        let keystroke = crate::engine::keymap::parse_keystroke(key).expect("a keystroke");
        window.update(|window, cx| window.dispatch_keystroke(keystroke, cx));
        window.run_until_parked();
    }

    #[gpui::test]
    fn a_typed_link_runs_and_closes(cx: &mut gpui::TestAppContext) {
        let (root, window) =
            crate::engine::ui::test_window(cx, |_, _| Host::new(MenuInput::Link(String::new())));
        draw(&root, window);
        click(window, "menu-input-link");
        press(window, "a");
        press(window, "b");
        press(window, "enter");
        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked.len(), 1, "one command");
        assert_eq!(asked[0].0, "text.link");
        assert_eq!(asked[0].1["url"], "ab");
        assert!(
            root.read_with(cx, |host, _| *host.closed.borrow()),
            "the window closes once it ran"
        );
    }

    #[gpui::test]
    fn a_simplify_amount_runs_its_tolerance(cx: &mut gpui::TestAppContext) {
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| {
            Host::new(MenuInput::Simplify(SIMPLIFY_DEFAULT))
        });
        draw(&root, window);
        click(window, "menu-input-simplify");
        press(window, "backspace");
        press(window, "backspace");
        press(window, "2");
        press(window, "5");
        click(window, "menu-input-simplify-run");
        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked[0].0, "vector.simplify");
        assert_eq!(asked[0].1["tolerance"], json!(simplify_tolerance(25.0)));
    }

    #[gpui::test]
    fn a_page_choice_runs_move_to_page(cx: &mut gpui::TestAppContext) {
        let (root, window) =
            crate::engine::ui::test_window(cx, |_, _| Host::new(MenuInput::MoveToPage));
        let other = window.update(|_, cx| {
            root.update(cx, |host, _| {
                let mut session = host.session.borrow_mut();
                session.doc_mut().expect("a document").add_page("Page 2")
            })
        });
        draw(&root, window);
        click(window, "menu-input-page-0");
        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked[0].0, "object.moveToPage");
        assert_eq!(asked[0].1["page"], json!(other));
    }

    #[gpui::test]
    fn motion_without_a_selected_frame_says_what_to_select(cx: &mut gpui::TestAppContext) {
        let (root, window) =
            crate::engine::ui::test_window(cx, |_, _| Host::new(MenuInput::MotionFromStates));
        draw(&root, window);
        assert!(window.debug_bounds("menu-input-motion").is_none());
        assert!(window.debug_bounds("menu-input-motion-hint").is_some());
    }

    #[gpui::test]
    fn motion_lists_the_other_frames_and_runs_the_pair(cx: &mut gpui::TestAppContext) {
        let (root, window) =
            crate::engine::ui::test_window(cx, |_, _| Host::new(MenuInput::MotionFromStates));
        let from = window.update(|_, cx| {
            root.update(cx, |host, _| {
                let mut session = host.session.borrow_mut();
                let page = session.page().expect("a page");
                let doc = session.doc_mut().expect("a document");
                let from = doc
                    .create(page, NodeKind::Frame, "From", 0.0, 0.0, 10.0, 10.0)
                    .expect("a frame");
                doc.create(page, NodeKind::Frame, "To", 20.0, 0.0, 10.0, 10.0)
                    .expect("a frame");
                // The `doc` borrow ends at its last use; `drop` on a reference
                // would do nothing and is not needed to release `session`.
                session
                    .execute("select.set", &json!({ "ids": [from] }))
                    .expect("a selection");
                from
            })
        });
        draw(&root, window);
        assert!(window.debug_bounds("menu-input-motion").is_some());
        click(window, "menu-input-frame-0");
        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked[0].0, "motion.fromStates");
        assert_eq!(asked[0].1["from"], json!(from));
    }
}
