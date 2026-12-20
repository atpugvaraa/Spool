//! A colour picked with the eyedropper while holding Cmd/Ctrl+Shift becomes a colour style or a
//! colour variable, as in the reference app: the eyedropper asks for this window
//! (`dialog.createFromColor`), which asks which to make, what to call it and (a variable) in which
//! collection, then runs `style.create` or `variable.create`.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/sampled_color.rs`. The model is the reference's;
//! the window is a GPUI element and every command leaves through the host's engine.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::color::Color;
use figcraft_doc::Document;
use figcraft_engine::Session;
use gpui::{
    div, px, rgb, AnyElement, Context, Div, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window,
};
use serde_json::{json, Value};

use super::panel_variables::unique_name;
use crate::theme;

/// The window's state: the colour, what to make of it and its name.
#[derive(Clone, Debug, PartialEq)]
pub struct SampledColor {
    /// The document it was picked in: the window goes when another is in front.
    pub uid: u64,
    /// `#RRGGBB`.
    pub color: String,
    /// A variable (else a style).
    pub variable: bool,
    pub name: String,
    /// The local collection a variable goes in (`None`: a new one).
    pub collection: Option<String>,
}

impl SampledColor {
    /// `dialog.createFromColor {color}` from the eyedropper: the window for `doc`, with the next
    /// free style name ("Color 1"…) and its first collection.
    pub fn request(data: &Value, uid: u64, doc: &Document) -> Option<Self> {
        let color = data
            .get("color")
            .and_then(Value::as_str)
            .and_then(Color::from_hex_or_name)?;
        let collection = figcraft_engine::library::local_collections(doc)
            .next()
            .map(|c| c.id.clone());
        Some(Self {
            uid,
            color: color.to_css_hex(),
            variable: false,
            name: next_name(doc, "Color"),
            collection,
        })
    }

    /// The command that makes what this asks for: a paint style, a colour variable in its
    /// collection, or (no collection) a new collection and the variable in it, one undo step.
    pub fn create_params(&self, doc: &Document) -> (&'static str, Value) {
        let name = self.name.trim();
        if !self.variable {
            return (
                "style.create",
                json!({"type": "paint", "name": name, "value": self.color}),
            );
        }
        let variable = |collection: Value| json!({"collection": collection, "name": name, "type": "color", "value": self.color});
        match &self.collection {
            Some(collection) => ("variable.create", variable(json!(collection))),
            None => {
                let taken = |name: &str| {
                    doc.variables
                        .collections
                        .iter()
                        .any(|collection| collection.name == name)
                };
                let collection = unique_name("Collection", taken);
                let new = json!({
                    "command": "variable.createCollection",
                    "params": {"name": collection, "modes": ["Mode 1"]},
                    "as": "collection"
                });
                let add = json!({
                    "command": "variable.create",
                    "params": variable(json!({"$ref": "collection"}))
                });
                (
                    "command.batch",
                    json!({"label": "Create variable", "commands": [new, add]}),
                )
            }
        }
    }
}

/// `base N` with the smallest N no style of the document is named.
pub fn next_name(doc: &Document, base: &str) -> String {
    (1..)
        .map(|number| format!("{base} {number}"))
        .find(|name| doc.styles.iter().all(|style| &style.name != name))
        .unwrap_or_else(|| base.to_owned())
}

// ═══════════════════════════════════════════════════════════════════════════
// The window
// ═══════════════════════════════════════════════════════════════════════════

/// What a surface hosting the Create from color window must be able to do.
///
/// The surface owns the engine and the window around it; the dialog never
/// creates the style or the variable itself.
pub trait SampledColorHost: Sized + 'static {
    /// Close the window.
    fn close_sampled_color(&mut self, cx: &mut Context<Self>);
    /// Run the create through the engine; true when it was made (a taken
    /// name leaves the window open to change it).
    fn run_sampled_color(
        &mut self,
        command: &'static str,
        params: Value,
        cx: &mut Context<Self>,
    ) -> bool;
}

/// The window's own state: the model, the open collection menu and the name
/// field's focus.
#[derive(Clone, Debug, PartialEq)]
pub struct SampledColorState {
    /// The colour, what to make and its name.
    pub model: SampledColor,
    /// Whether the collection menu is open.
    collection_open: bool,
    /// The keyboard focus of the name field, made once.
    name_focus: Option<FocusHandle>,
    /// A focus request waiting for the next frame.
    focus_requested: bool,
}

impl SampledColorState {
    /// The state a window starts in, over a model.
    pub fn new(model: SampledColor) -> Self {
        Self {
            model,
            collection_open: false,
            name_focus: None,
            focus_requested: true,
        }
    }
}

/// The shared state a surface holds for the window.
pub type SampledColorHandle = Rc<RefCell<SampledColorState>>;

/// How loud a button is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tone {
    /// A secondary action.
    Quiet,
    /// The window's main action.
    Primary,
}

/// The keyboard focus of the name field, made once.
fn name_focus<T: SampledColorHost>(state: &SampledColorHandle, cx: &mut Context<T>) -> FocusHandle {
    let mut state = state.borrow_mut();
    state
        .name_focus
        .get_or_insert_with(|| cx.focus_handle())
        .clone()
}

/// Take a pending focus request, after the frame that made it.
fn focus_if_asked<T: SampledColorHost>(
    state: &SampledColorHandle,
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
fn button<T: SampledColorHost>(
    id: &'static str,
    label: &str,
    tone: Tone,
    on_click: Option<impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static>,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let enabled = on_click.is_some();
    let mut out = div()
        .id(id)
        .debug_selector(move || id.to_owned())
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

/// One choice: a filled dot when on, its label, and the click that takes it.
fn radio<T: SampledColorHost>(
    id: &'static str,
    on: bool,
    label: &str,
    on_click: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex()
        .items_center()
        .gap_1()
        .text_xs()
        .text_color(rgb(theme::tokens_now().text))
        .cursor_pointer()
        .child(
            div()
                .w(px(10.0))
                .h(px(10.0))
                .rounded_full()
                .border_1()
                .border_color(rgb(if on {
                    theme::tokens_now().accent
                } else {
                    theme::BORDER_SOFT
                }))
                .bg(rgb(if on {
                    theme::tokens_now().accent
                } else {
                    theme::tokens_now().bg
                })),
        )
        .child(label.to_owned())
        .on_click(cx.listener(move |host, _, window, cx| on_click(host, window, cx)))
}

/// One text field: its text or its hint, and the keys it takes.
fn text_field<T: SampledColorHost>(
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

/// Type into or delete from the name field.
fn edit_name<T: SampledColorHost>(
    state: &SampledColorHandle,
    key: &str,
    typed: Option<&str>,
    cx: &mut Context<T>,
) {
    let mut state = state.borrow_mut();
    match key {
        "backspace" => {
            state.model.name.pop();
        }
        _ => match typed.filter(|typed| typed.chars().count() == 1) {
            Some(typed) => state.model.name.push_str(typed),
            None => return,
        },
    }
    cx.notify();
}

/// Run the create the fields describe, then close the window when it was made.
fn create<T: SampledColorHost>(
    host: &mut T,
    state: &SampledColorHandle,
    session: &Rc<RefCell<Session>>,
    cx: &mut Context<T>,
) {
    let params = {
        let state = state.borrow();
        if state.model.name.trim().is_empty() {
            return;
        }
        let session = session.borrow();
        let Ok(doc) = session.doc() else {
            return;
        };
        state.model.create_params(doc)
    };
    let (command, params) = params;
    if host.run_sampled_color(command, params, cx) {
        host.close_sampled_color(cx);
    }
}

/// A variable's collection: one of the file's, or a new one.
fn collection_picker<T: SampledColorHost>(
    state: &SampledColorHandle,
    collections: &[(String, String)],
    cx: &mut Context<T>,
) -> AnyElement {
    let (shown, open) = {
        let state = state.borrow();
        let shown = state
            .model
            .collection
            .as_ref()
            .and_then(|id| collections.iter().find(|c| &c.0 == id))
            .map_or_else(|| "New collection".to_owned(), |c| c.1.clone());
        (shown, state.collection_open)
    };
    let toggle = {
        let state = Rc::clone(state);
        move |_: &mut T, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<T>| {
            let mut state = state.borrow_mut();
            state.collection_open = !state.collection_open;
            cx.notify();
        }
    };
    let picker = div()
        .id("sampled-collection")
        .debug_selector(|| "sampled-collection".to_owned())
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .id("sampled-collection-toggle")
                .debug_selector(|| "sampled-collection-toggle".to_owned())
                .h(px(24.0))
                .px(px(8.0))
                .flex()
                .items_center()
                .justify_between()
                .rounded_md()
                .bg(rgb(theme::tokens_now().bg))
                .border_1()
                .border_color(rgb(theme::BORDER_SOFT))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text))
                .cursor_pointer()
                .child(shown)
                .child("\u{25be}")
                .on_click(cx.listener(toggle)),
        );
    if !open {
        return picker.into_any_element();
    }
    let mut menu = div()
        .id("sampled-collection-menu")
        .debug_selector(|| "sampled-collection-menu".to_owned())
        .flex()
        .flex_col()
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .bg(rgb(theme::tokens_now().field));
    for (i, (id, label)) in collections.iter().enumerate() {
        let state = Rc::clone(state);
        let chosen = id.clone();
        menu = menu.child(
            div()
                .id(SharedString::from(format!("sampled-collection-{i}")))
                .debug_selector(move || format!("sampled-collection-{i}"))
                .px_2()
                .py_1()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .child(label.clone())
                .on_click(cx.listener(move |_: &mut T, _, _, cx| {
                    let mut state = state.borrow_mut();
                    state.model.collection = Some(chosen.clone());
                    state.collection_open = false;
                    cx.notify();
                })),
        );
    }
    let new_state = Rc::clone(state);
    menu = menu.child(
        div()
            .id("sampled-collection-new")
            .debug_selector(|| "sampled-collection-new".to_owned())
            .px_2()
            .py_1()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .child("New collection")
            .on_click(cx.listener(move |_: &mut T, _, _, cx| {
                let mut state = new_state.borrow_mut();
                state.model.collection = None;
                state.collection_open = false;
                cx.notify();
            })),
    );
    picker.child(menu).into_any_element()
}

/// Create from color: the swatch, Style or Variable, the name, a variable's
/// collection, Cancel and Create (Enter creates).
pub fn sampled_color_dialog<T: SampledColorHost>(
    state: &SampledColorHandle,
    session: &Rc<RefCell<Session>>,
    window: &mut Window,
    cx: &mut Context<T>,
) -> AnyElement {
    let focus = name_focus(state, cx);
    focus_if_asked(state, &focus, window, cx);
    let collections: Vec<(String, String)> = session
        .borrow()
        .doc()
        .map(|doc| {
            figcraft_engine::library::local_collections(doc)
                .map(|collection| (collection.id.clone(), collection.name.clone()))
                .collect()
        })
        .unwrap_or_default();
    let model = state.borrow().model.clone();
    let ready = !model.name.trim().is_empty();

    let pick_style = {
        let state = Rc::clone(state);
        move |_: &mut T, _window: &mut Window, cx: &mut Context<T>| {
            state.borrow_mut().model.variable = false;
            cx.notify();
        }
    };
    let pick_variable = {
        let state = Rc::clone(state);
        move |_: &mut T, _window: &mut Window, cx: &mut Context<T>| {
            state.borrow_mut().model.variable = true;
            cx.notify();
        }
    };
    let cancel = |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
        host.close_sampled_color(cx);
    };
    let create_click = {
        let state = Rc::clone(state);
        let session = Rc::clone(session);
        move |host: &mut T, _window: &mut Window, cx: &mut Context<T>| {
            create(host, &state, &session, cx);
        }
    };
    let create_click = ready.then_some(create_click);
    let name_key = {
        let state = Rc::clone(state);
        let session = Rc::clone(session);
        move |host: &mut T, key: &str, typed: Option<&str>, cx: &mut Context<T>| match key {
            "escape" => host.close_sampled_color(cx),
            "enter" => create(host, &state, &session, cx),
            _ => edit_name(&state, key, typed, cx),
        }
    };

    let hex = model.color.trim_start_matches('#').to_uppercase();
    let swatch = u32::from_str_radix(&hex, 16).unwrap_or(0);

    div()
        .id("sampled-color-window")
        .debug_selector(|| "sampled-color-window".to_owned())
        .flex()
        .flex_col()
        .w(px(280.0))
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
                .child("Create from color"),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().w(px(24.0)).h(px(24.0)).rounded_sm().bg(rgb(swatch)))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text))
                        .child(hex),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(radio(
                    "sampled-style",
                    !model.variable,
                    "Style",
                    pick_style,
                    cx,
                ))
                .child(radio(
                    "sampled-variable",
                    model.variable,
                    "Variable",
                    pick_variable,
                    cx,
                )),
        )
        .child(text_field(
            "sampled-name",
            &focus,
            &model.name,
            "Name",
            name_key,
            cx,
        ))
        .children(
            model
                .variable
                .then(|| collection_picker(state, &collections, cx)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .child(button(
                    "sampled-cancel",
                    "Cancel",
                    Tone::Quiet,
                    Some(cancel),
                    cx,
                ))
                .child(button(
                    "sampled-create",
                    "Create",
                    Tone::Primary,
                    create_click,
                    cx,
                )),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Document {
        Document::new("sampled")
    }

    #[test]
    fn a_request_reads_the_colour_and_the_next_name() {
        let sampled = SampledColor::request(&json!({"color": "#ff0000"}), 7, &doc())
            .expect("a readable colour");
        assert_eq!(sampled.uid, 7);
        assert_eq!(sampled.color, "#FF0000");
        assert_eq!(sampled.name, "Color 1");
        assert!(!sampled.variable);
        assert_eq!(sampled.collection, None, "a document with no collection");
    }

    #[test]
    fn a_request_without_a_readable_colour_asks_nothing() {
        assert!(SampledColor::request(&json!({}), 1, &doc()).is_none());
        assert!(SampledColor::request(&json!({"color": "not a colour"}), 1, &doc()).is_none());
    }

    #[test]
    fn a_style_create_carries_the_paint() {
        let mut sampled =
            SampledColor::request(&json!({"color": "#00ff00"}), 1, &doc()).expect("a colour");
        sampled.name = "  Brand green  ".to_owned();
        let (command, params) = sampled.create_params(&doc());
        assert_eq!(command, "style.create");
        assert_eq!(params["type"], "paint");
        assert_eq!(params["name"], "Brand green", "the name is trimmed");
        assert_eq!(params["value"], "#00FF00");
    }

    #[test]
    fn a_variable_goes_in_its_collection() {
        let mut sampled =
            SampledColor::request(&json!({"color": "#0000ff"}), 1, &doc()).expect("a colour");
        sampled.variable = true;
        sampled.collection = Some("collection-1".to_owned());
        let (command, params) = sampled.create_params(&doc());
        assert_eq!(command, "variable.create");
        assert_eq!(params["collection"], "collection-1");
        assert_eq!(params["type"], "color");
        assert_eq!(params["value"], "#0000FF");
    }

    #[test]
    fn a_variable_without_a_collection_creates_one_in_the_same_undo_step() {
        let mut sampled =
            SampledColor::request(&json!({"color": "#123456"}), 1, &doc()).expect("a colour");
        sampled.variable = true;
        let (command, params) = sampled.create_params(&doc());
        assert_eq!(command, "command.batch");
        assert_eq!(
            params["commands"][0]["command"],
            "variable.createCollection"
        );
        assert_eq!(params["commands"][0]["params"]["name"], "Collection");
        assert_eq!(params["commands"][1]["command"], "variable.create");
        assert_eq!(
            params["commands"][1]["params"]["collection"],
            json!({"$ref": "collection"})
        );
    }

    #[test]
    fn the_next_name_counts_from_one() {
        assert_eq!(next_name(&doc(), "Color"), "Color 1");
        assert_eq!(next_name(&doc(), "Paint"), "Paint 1");
    }

    // ── The window, in a real window ─────────────────────────────────────────

    use gpui::{point, size, Entity, Modifiers, Render, VisualTestContext};

    /// A surface for the window to live on: it draws it and remembers what it
    /// was asked to do.
    struct Host {
        state: SampledColorHandle,
        session: Rc<RefCell<Session>>,
        asked: Rc<RefCell<Vec<(&'static str, Value)>>>,
        closed: Rc<RefCell<bool>>,
    }

    impl Host {
        fn new() -> Self {
            let model = SampledColor {
                uid: 0,
                color: "#FF0000".to_owned(),
                variable: false,
                name: "Color 1".to_owned(),
                collection: None,
            };
            Self {
                state: Rc::new(RefCell::new(SampledColorState::new(model))),
                session: Rc::new(RefCell::new(Session::new())),
                asked: Rc::new(RefCell::new(Vec::new())),
                closed: Rc::new(RefCell::new(false)),
            }
        }
    }

    impl SampledColorHost for Host {
        fn close_sampled_color(&mut self, cx: &mut Context<Self>) {
            *self.closed.borrow_mut() = true;
            cx.notify();
        }

        fn run_sampled_color(
            &mut self,
            command: &'static str,
            params: Value,
            cx: &mut Context<Self>,
        ) -> bool {
            self.asked.borrow_mut().push((command, params));
            cx.notify();
            true
        }
    }

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            sampled_color_dialog(&self.state, &self.session, window, cx)
        }
    }

    /// Draw the window and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(320.0), px(400.0)),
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
    fn typing_a_name_and_creating_asks_the_host(cx: &mut gpui::TestAppContext) {
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host::new());
        draw(&root, window);
        click(window, "sampled-name");
        press(window, "a");
        press(window, "enter");
        let asked = root.read_with(cx, |host, _| host.asked.borrow().clone());
        assert_eq!(asked.len(), 1, "one create");
        assert_eq!(asked[0].0, "style.create");
        assert_eq!(asked[0].1["name"], "Color 1a");
        assert!(
            root.read_with(cx, |host, _| *host.closed.borrow()),
            "the window closes once the create was made"
        );
    }

    #[gpui::test]
    fn the_variable_choice_shows_the_collection_and_cancel_closes(cx: &mut gpui::TestAppContext) {
        let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host::new());
        draw(&root, window);
        assert!(
            window.debug_bounds("sampled-collection-toggle").is_none(),
            "a style has no collection"
        );
        click(window, "sampled-variable");
        draw(&root, window);
        assert!(
            window.debug_bounds("sampled-collection-toggle").is_some(),
            "a variable picks one"
        );
        click(window, "sampled-cancel");
        assert!(root.read_with(cx, |host, _| *host.closed.borrow()));
    }
}
