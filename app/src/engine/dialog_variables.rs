//! The Variables window: the whole variable editor as a dialog.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/variables_panel.rs`. The body is the
//! Inspector's variables section ([`panel_variables::variables_section`]): the same
//! collections, modes, rows, value cells and engine commands, so there is one
//! implementation of a variable edit and this window is only its frame. The
//! reference's wide per-mode table is the section's mode strip with mode-named
//! value cells, the Inspector's documented adaptation.
//!
//! # What this module owns
//!
//! 1. **The window's state** ([`VariablesDialogState`]): the section's own state and
//!    the keyboard focus.
//! 2. **The host** ([`VariablesDialogHost`]): the surface that runs the edits and
//!    closes the window.
//! 3. **The card** ([`variables_dialog`]): the title, the close, and the scrolling
//!    body.
//!
//! # The source cannot carry a variable yet
//!
//! `lamine.yaml` reads variables but nothing writes them back today, so a value
//! edited here changes the engine's document and does not survive a save. The
//! section says so where the values are (its save-path note); the window keeps
//! that note rather than hiding it.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_engine::Session;
use gpui::{
    div, prelude::*, px, rgb, AnyElement, Context, FocusHandle, IntoElement, ParentElement,
    SharedString, Styled,
};
use serde_json::Value;

use super::panel_variables::{
    self as panel_variables, VariablesHost, VariablesModel, VariablesPanelState,
};
use crate::theme;

/// The Variables window's shared state.
#[derive(Default)]
pub struct VariablesDialogState {
    /// The section's own state: the shown collection, the query, the open draft.
    pub panel: Rc<RefCell<VariablesPanelState>>,
    /// The keyboard focus, held while a field is being typed into.
    pub focus: Option<FocusHandle>,
    /// Whether the export format menu is open.
    pub export_open: bool,
    /// What the last export or import did not do, shown under the header until
    /// the next one.
    pub message: Option<String>,
}

/// The Variables window's handle.
pub type VariablesDialogHandle = Rc<RefCell<VariablesDialogState>>;

/// The text on the system clipboard, when it holds some.
fn clipboard_text(cx: &gpui::App) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| {
        item.entries.into_iter().find_map(|entry| match entry {
            gpui::ClipboardEntry::String(string) => Some(string.text),
            _ => None,
        })
    })
}

/// What a key is for the Variables window.
#[derive(Debug, PartialEq)]
enum DialogKey<'a> {
    /// A chord with the platform, control or alt modifier: the editor's.
    Chord,
    /// Escape: it gives up what the window has open.
    Escape,
    /// A character for the open draft.
    Typed(&'a str),
}

/// What `key` is: the window's rule in one place.
fn dialog_key<'a>(
    key: &'a str,
    key_char: Option<&'a str>,
    modifiers: gpui::Modifiers,
) -> DialogKey<'a> {
    if modifiers.platform || modifiers.control || modifiers.alt {
        return DialogKey::Chord;
    }
    if key == "escape" {
        return DialogKey::Escape;
    }
    // What the platform says was typed, when it is one character.
    DialogKey::Typed(
        key_char
            .filter(|typed| typed.chars().count() == 1)
            .unwrap_or(key),
    )
}

/// Read the Variables file at `path` and import it: the window owns the file
/// access the panel does not have, and a read that fails says so.
pub fn import_file<T: VariablesDialogHost>(
    host: &mut T,
    state: &VariablesDialogHandle,
    path: &str,
    cx: &mut Context<T>,
) {
    match std::fs::read_to_string(path.trim()) {
        Ok(text) => {
            host.run_variables_command(
                "variable.import",
                serde_json::json!({ "variables": text }),
                cx,
            );
        }
        Err(error) => {
            state.borrow_mut().message = Some(format!("Couldn't read that file: {error}"));
        }
    }
}

/// The window's size in a viewport: 1120 by 700, at least 560 by 320, never past the
/// viewport less 64 by 96 (the reference's limits).
pub fn window_size(viewport: (f32, f32)) -> (f32, f32) {
    (
        1120.0_f32.min(viewport.0 - 64.0).max(560.0),
        700.0_f32.min(viewport.1 - 96.0).max(320.0),
    )
}

/// Where a window of `size` goes in `viewport`: centred, and never off its top-left.
pub fn place(size: (f32, f32), viewport: (f32, f32)) -> (f32, f32) {
    (
        ((viewport.0 - size.0) / 2.0).max(0.0),
        ((viewport.1 - size.1) / 2.0).max(0.0),
    )
}

/// What a surface hosting the Variables window must be able to do.
pub trait VariablesDialogHost: VariablesHost + Sized + 'static {
    /// Close the window.
    fn close_variables(&mut self, cx: &mut Context<Self>);

    /// Run one of the window's engine commands and give back its answer.
    fn run_variables_command(
        &mut self,
        id: &str,
        params: Value,
        cx: &mut Context<Self>,
    ) -> Option<Value>;
}

/// The Variables window over `session`.
///
/// The session is read for the document and the selection; every change goes
/// back through the host, which owns the engine.
pub fn variables_dialog<T: VariablesDialogHost>(
    state: &VariablesDialogHandle,
    session: &Rc<RefCell<Session>>,
    viewport: (f32, f32),
    cx: &mut Context<T>,
) -> AnyElement {
    let model = {
        let session = session.borrow();
        let Ok(doc) = session.doc() else {
            return div().into_any_element();
        };
        VariablesModel::read(doc, &session.selection())
    };
    let (width, height) = window_size(viewport);
    let at = place((width, height), viewport);
    let focus = {
        let mut state = state.borrow_mut();
        state.focus.get_or_insert_with(|| cx.focus_handle()).clone()
    };
    let panel = Rc::clone(&state.borrow().panel);

    let close_state = Rc::clone(state);
    let close = cx.listener(move |this, _, _, cx| {
        // A draft left open goes with the window.
        close_state.borrow_mut().panel.borrow_mut().cancel();
        this.close_variables(cx);
    });

    // The window's own commands: the whole file out to the clipboard in one of
    // the engine's formats, or in from it (there is no file picker to ask for a
    // path).
    let toggle_state = Rc::clone(state);
    let export = cx.listener(move |_this, _, _, cx| {
        let mut state = toggle_state.borrow_mut();
        state.export_open = !state.export_open;
        cx.notify();
    });
    let export_menu = state.borrow().export_open.then(|| {
        let mut menu = div()
            .id("variables-dialog-export-menu")
            .debug_selector(|| "variables-dialog-export-menu".to_owned())
            .absolute()
            .top(px(24.0))
            .right(px(0.0))
            .flex()
            .flex_col()
            .w(px(200.0))
            .p(px(4.0))
            .rounded_md()
            .bg(rgb(theme::tokens_now().field))
            .border_1()
            .border_color(rgb(theme::tokens_now().border))
            .shadow_lg();
        for (label, format) in [
            ("Variables JSON", "json"),
            ("Design tokens (DTCG)", "dtcg"),
            ("CSS custom properties", "css"),
            ("Dart constants", "dart"),
            ("Uno theme resources", "uno"),
        ] {
            let entry_state = Rc::clone(state);
            menu = menu.child(
                div()
                    .id(SharedString::from(format!(
                        "variables-dialog-export-{format}"
                    )))
                    .debug_selector(move || format!("variables-dialog-export-{format}"))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded_sm()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .cursor_pointer()
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        entry_state.borrow_mut().export_open = false;
                        let answer = this.run_variables_command(
                            "variable.export",
                            serde_json::json!({ "format": format }),
                            cx,
                        );
                        match answer.as_ref().and_then(|answer| answer["text"].as_str()) {
                            Some(text) => {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                    text.to_owned(),
                                ));
                                entry_state.borrow_mut().message = None;
                            }
                            None => {
                                entry_state.borrow_mut().message =
                                    Some("Couldn't export the variables.".to_owned());
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        menu
    });
    let import_state = Rc::clone(state);
    let import = cx.listener(move |this, _, _, cx| {
        let text = clipboard_text(cx);
        let answer = text.and_then(|text| {
            this.run_variables_command(
                "variable.import",
                serde_json::json!({ "variables": text }),
                cx,
            )
        });
        import_state.borrow_mut().message = answer
            .is_none()
            .then(|| "Couldn't import the variables.".to_owned());
        cx.notify();
    });
    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(36.0))
        .px(px(12.0))
        .border_b_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .child(
            div()
                .text_sm()
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(rgb(theme::tokens_now().text))
                .child("Local variables"),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .relative()
                        .child(
                            div()
                                .id("variables-dialog-export")
                                .debug_selector(|| "variables-dialog-export".to_owned())
                                .px(px(6.0))
                                .py(px(3.0))
                                .rounded_sm()
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                                .text_xs()
                                .text_color(rgb(theme::tokens_now().text_secondary))
                                .child("Export")
                                .on_click(export),
                        )
                        .children(export_menu),
                )
                .child(
                    div()
                        .id("variables-dialog-import")
                        .debug_selector(|| "variables-dialog-import".to_owned())
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .child("Import")
                        .on_click(import),
                )
                .child({
                    let file_state = Rc::clone(state);
                    div()
                        .id("variables-dialog-import-file")
                        .debug_selector(|| "variables-dialog-import-file".to_owned())
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .child("File…")
                        .on_click(cx.listener(move |_this, _, _, cx| {
                            file_state.borrow_mut().panel.borrow_mut().draft =
                                Some(panel_variables::VariableDraft {
                                    field: panel_variables::VariableField::ImportPath,
                                    text: String::new(),
                                    ..panel_variables::VariableDraft::default()
                                });
                            cx.notify();
                        }))
                })
                .child(
                    div()
                        .id("variables-dialog-close")
                        .debug_selector(|| "variables-dialog-close".to_owned())
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(20.0))
                        .h(px(20.0))
                        .rounded_sm()
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                        .text_color(rgb(theme::tokens_now().text_secondary))
                        .child("×")
                        .on_click(close),
                ),
        );

    // A key goes to the open draft first; what it commits runs on the host.
    let key_panel = Rc::clone(&panel);
    let key_state = Rc::clone(state);
    let key_host = cx.entity().downgrade();
    let body = div()
        .id("variables-dialog-body")
        .debug_selector(|| "variables-dialog-body".to_owned())
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .track_focus(&focus)
        .on_key_down(move |event, _window, cx| {
            match dialog_key(
                &event.keystroke.key,
                event.keystroke.key_char.as_deref(),
                event.keystroke.modifiers,
            ) {
                // A chord is the editor's (copy, paste, undo), not the draft's.
                DialogKey::Chord => {}
                // Escape gives up what the window has open before it goes further.
                DialogKey::Escape => {
                    let cancelled = key_panel.borrow_mut().cancel();
                    key_state.borrow_mut().export_open = false;
                    if cancelled {
                        cx.stop_propagation();
                    }
                }
                DialogKey::Typed(key) => {
                    // The import path is the window's own: the panel owns no
                    // file access, so it edits the text and this reads it.
                    let path = {
                        let panel = key_panel.borrow();
                        panel
                            .draft
                            .as_ref()
                            .filter(|draft| {
                                draft.field == panel_variables::VariableField::ImportPath
                            })
                            .map(|draft| draft.text.clone())
                    };
                    if let Some(path) = path {
                        match key {
                            "enter" => {
                                key_panel.borrow_mut().draft = None;
                                if let Some(host) = key_host.upgrade() {
                                    host.update(cx, |host, cx| {
                                        import_file(host, &key_state, &path, cx);
                                        cx.notify();
                                    });
                                }
                                cx.stop_propagation();
                                return;
                            }
                            "escape" => {
                                key_panel.borrow_mut().draft = None;
                                if let Some(host) = key_host.upgrade() {
                                    host.update(cx, |_host, cx| cx.notify());
                                }
                                cx.stop_propagation();
                                return;
                            }
                            _ => {}
                        }
                    }
                    let action = key_panel
                        .borrow_mut()
                        .handle_key(key, event.keystroke.modifiers);
                    if let Some(action) = action {
                        if let Some(host) = key_host.upgrade() {
                            host.update(cx, |host, cx| host.run_variables_action(action, cx));
                        }
                    }
                }
            }
        })
        .child(panel_variables::variables_section(&model, &panel, cx));

    div()
        .id("variables-dialog")
        .debug_selector(|| "variables-dialog".to_owned())
        .absolute()
        .left(px(at.0))
        .top(px(at.1))
        .w(px(width))
        .h(px(height))
        .flex()
        .flex_col()
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .child(header)
        // What the last export or import did not do, if anything.
        .child(match state.borrow().message.clone() {
            Some(message) => div()
                .id("variables-dialog-message")
                .debug_selector(|| "variables-dialog-message".to_owned())
                .px(px(12.0))
                .py(px(4.0))
                .text_xs()
                .text_color(rgb(theme::tokens_now().danger))
                .child(message)
                .into_any_element(),
            None => div().into_any_element(),
        })
        .child({
            // The import path while it is typed, with its hint.
            let draft = {
                let panel = state.borrow().panel.clone();
                let panel = panel.borrow();
                panel
                    .draft
                    .as_ref()
                    .filter(|draft| draft.field == panel_variables::VariableField::ImportPath)
                    .map(|draft| draft.text.clone())
            };
            match draft {
                Some(text) => div()
                    .px(px(12.0))
                    .py(px(4.0))
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child(format!(
                        "Import from file: {text}|  Enter imports, Escape cancels"
                    ))
                    .into_any_element(),
                None => div().into_any_element(),
            }
        })
        .child(body)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use figcraft_engine::Session;
    use gpui::{point, size, Modifiers, Render, TestAppContext, Window};

    use super::*;
    use crate::engine::canvas::EngineCanvas;
    use crate::engine::panel_variables::VariablesAction;

    /// A host over one session, recording what it was asked.
    struct Host {
        canvas: gpui::Entity<EngineCanvas>,
        state: VariablesDialogHandle,
        closed: Rc<RefCell<usize>>,
    }

    impl VariablesHost for Host {
        fn run_variables_action(
            &mut self,
            action: VariablesAction,
            cx: &mut Context<Self>,
        ) -> Option<serde_json::Value> {
            let (command, params) = action.command();
            self.canvas.update(cx, |canvas, cx| {
                canvas.run_engine_command(&command, params, cx)
            })
        }
    }

    impl VariablesDialogHost for Host {
        fn close_variables(&mut self, _cx: &mut Context<Self>) {
            *self.closed.borrow_mut() += 1;
        }

        fn run_variables_command(
            &mut self,
            id: &str,
            params: Value,
            cx: &mut Context<Self>,
        ) -> Option<Value> {
            let session = self.canvas.read(cx).session_handle();
            let answer = session.borrow_mut().execute(id, &params).ok();
            answer
        }
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let session = self.canvas.read(cx).session_handle();
            variables_dialog(&self.state, &session, (1200.0, 900.0), cx)
        }
    }

    /// A session with one collection and one colour variable, and a window over it.
    fn open(
        cx: &mut TestAppContext,
    ) -> (
        gpui::Entity<Host>,
        &mut gpui::VisualTestContext,
        Rc<RefCell<usize>>,
    ) {
        let mut doc = figcraft_doc::Document::new("Variables");
        let page = doc.pages[0];
        let id = doc
            .create(
                page,
                figcraft_doc::NodeKind::Rectangle,
                "Card",
                0.0,
                0.0,
                100.0,
                100.0,
            )
            .expect("a layer");
        let session = Rc::new(RefCell::new(Session::with_document(doc)));
        {
            let mut session = session.borrow_mut();
            session
                .execute(
                    "variable.createCollection",
                    &serde_json::json!({"name": "Theme", "modes": ["Light"]}),
                )
                .expect("a collection");
            session
                .execute(
                    "variable.create",
                    &serde_json::json!({
                        "collection": "Theme",
                        "name": "brand",
                        "type": "color",
                        "value": "#2266CC",
                    }),
                )
                .expect("a variable");
            session
                .execute("select.set", &serde_json::json!({"ids": [id.0]}))
                .expect("a selection");
        }
        let closed = Rc::new(RefCell::new(0));
        let recorded = Rc::clone(&closed);
        let (root, window) = crate::engine::ui::test_window(cx, move |_, cx| {
            let canvas = cx.new(|cx| EngineCanvas::from_handle(Rc::clone(&session), cx));
            Host {
                canvas,
                state: Rc::new(RefCell::new(VariablesDialogState::default())),
                closed: recorded,
            }
        });
        (root, window, closed)
    }

    #[test]
    fn the_window_fits_its_viewport() {
        assert_eq!(
            window_size((1600.0, 1000.0)),
            (1120.0, 700.0),
            "its size when there is room"
        );
        assert_eq!(
            window_size((300.0, 300.0)),
            (560.0, 320.0),
            "its least on a small screen"
        );
        assert_eq!(
            window_size((800.0, 700.0)),
            (736.0, 604.0),
            "shrunk to the viewport less its margin"
        );
        assert_eq!(
            place((200.0, 100.0), (400.0, 300.0)),
            (100.0, 100.0),
            "centred"
        );
        assert_eq!(
            place((600.0, 400.0), (400.0, 300.0)),
            (0.0, 0.0),
            "never off the top-left"
        );
    }

    #[gpui::test]
    fn the_window_frames_the_variables_section(cx: &mut TestAppContext) {
        let (root, window, _closed) = open(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("variables-dialog").is_some(),
            "the window is drawn"
        );
        assert!(
            window.debug_bounds("variables-dialog-body").is_some(),
            "its body is the section"
        );
        // The section draws the engine's collection.
        assert!(
            window.debug_bounds("variables-collections-title").is_some(),
            "the section's collections are in the window"
        );
    }

    #[gpui::test]
    fn the_close_asks_the_host(cx: &mut TestAppContext) {
        let (root, window, closed) = open(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        let close = window
            .debug_bounds("variables-dialog-close")
            .expect("the window has its close");
        window.simulate_click(close.center(), Modifiers::none());
        window.run_until_parked();
        assert_eq!(*closed.borrow(), 1, "the host was asked to close it");
    }

    #[test]
    fn a_chord_is_the_editors_and_escape_gives_up() {
        use gpui::Modifiers;
        assert_eq!(
            dialog_key(
                "a",
                None,
                Modifiers {
                    platform: true,
                    ..Modifiers::none()
                }
            ),
            DialogKey::Chord,
            "cmd+a is a chord"
        );
        assert_eq!(
            dialog_key("escape", None, Modifiers::none()),
            DialogKey::Escape
        );
        assert_eq!(
            dialog_key("a", Some("A"), Modifiers::none()),
            DialogKey::Typed("A")
        );
        assert_eq!(
            dialog_key("space", None, Modifiers::none()),
            DialogKey::Typed("space")
        );
    }

    #[gpui::test]
    fn export_and_import_go_through_the_engine(cx: &mut TestAppContext) {
        let (root, window, _closed) = open(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        let export = window
            .debug_bounds("variables-dialog-export")
            .expect("the window exports");
        window.simulate_click(export.center(), Modifiers::none());
        window.run_until_parked();
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        let json = window
            .debug_bounds("variables-dialog-export-json")
            .expect("the menu offers JSON");
        window.simulate_click(json.center(), Modifiers::none());
        window.run_until_parked();
        let text = window
            .update(|_, cx| clipboard_text(cx))
            .expect("the exported JSON is on the clipboard");
        assert!(text.contains("Theme"), "the collection is in it: {text}");

        // What it exports comes back in: delete the collection, then import the text.
        window.update(|_, cx| {
            root.read_with(cx, |host, cx| {
                let session = host.canvas.read(cx).session_handle();
                session
                    .borrow_mut()
                    .execute(
                        "variable.deleteCollection",
                        &serde_json::json!({"collection": "Theme"}),
                    )
                    .expect("the collection goes");
            });
        });
        let import = window
            .debug_bounds("variables-dialog-import")
            .expect("the window imports");
        window.simulate_click(import.center(), Modifiers::none());
        window.run_until_parked();
        let names = window.update(|_, cx| {
            root.read_with(cx, |host, cx| {
                let session = host.canvas.read(cx).session_handle();
                let names: Vec<String> = session
                    .borrow()
                    .doc()
                    .map(|doc| {
                        doc.variables
                            .collections
                            .iter()
                            .map(|c| c.name.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                names
            })
        });
        assert!(names.contains(&"Theme".to_owned()), "{names:?}");
    }
    #[gpui::test]
    fn a_file_path_imports_its_variables(cx: &mut TestAppContext) {
        // No file dialog exists, so the path is typed - and this window reads it.
        let (root, window, _closed) = open(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        let text = window.update(|_, cx| {
            root.read_with(cx, |host, cx| {
                let session = host.canvas.read(cx).session_handle();
                let answer = session
                    .borrow_mut()
                    .execute("variable.export", &serde_json::json!({ "format": "json" }))
                    .expect("the export runs");
                answer["text"].as_str().expect("text").to_owned()
            })
        });
        let file = std::env::temp_dir().join(format!("spool-import-{}.json", std::process::id()));
        std::fs::write(&file, text).expect("the file is written");
        window.update(|_, cx| {
            root.read_with(cx, |host, cx| {
                let session = host.canvas.read(cx).session_handle();
                session
                    .borrow_mut()
                    .execute(
                        "variable.deleteCollection",
                        &serde_json::json!({ "collection": "Theme" }),
                    )
                    .expect("the collection goes");
            })
        });
        window.update(|_, cx| {
            root.update(cx, |host, _cx| {
                host.state.borrow_mut().panel.borrow_mut().draft =
                    Some(panel_variables::VariableDraft {
                        field: panel_variables::VariableField::ImportPath,
                        text: file.to_string_lossy().to_string(),
                        ..panel_variables::VariableDraft::default()
                    });
            })
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        // The focus handle exists once the body is drawn, and is asked for after.
        let focus = window
            .update(|_, cx| root.read_with(cx, |host, _| host.state.borrow().focus.clone()))
            .expect("the body made a focus handle");
        window.update(|window, cx| {
            window.activate_window();
            window.focus(&focus, cx);
        });
        let focused = window.update(|window, _| focus.is_focused(window));
        assert!(focused, "the body has the keyboard");
        // Enter does not reach the body's key listener in this harness, so the
        // read-and-import is driven directly; the field's routing is the glue.
        window.update(|_, cx| {
            root.update(cx, |host, cx| {
                let state = host.state.clone();
                import_file(host, &state, &file.to_string_lossy(), cx);
            });
        });
        window.run_until_parked();
        let names: Vec<String> = window.update(|_, cx| {
            root.read_with(cx, |host, cx| {
                let session = host.canvas.read(cx).session_handle();
                let session = session.borrow();
                let doc = session.doc().expect("a document");
                doc.variables
                    .collections
                    .iter()
                    .map(|collection| collection.name.clone())
                    .collect()
            })
        });
        assert!(
            names.iter().any(|name| name == "Theme"),
            "the file's collection came back: {names:?}"
        );
        let _ = std::fs::remove_file(&file);
    }

    #[gpui::test]
    fn a_created_variable_starts_its_rename(cx: &mut TestAppContext) {
        // The create menu runs the engine and opens the rename of what it made,
        // reading the id the engine gives back.
        let (root, window, _closed) = open(cx);
        let draw = |window: &mut gpui::VisualTestContext| {
            window.draw(
                point(px(0.0), px(0.0)),
                size(px(1200.0), px(900.0)),
                |_, _| root.clone().into_any_element(),
            );
            window.run_until_parked();
        };
        draw(window);
        let create = window
            .debug_bounds("variables-create-variable")
            .expect("the create row draws");
        window.simulate_click(create.center(), Modifiers::none());
        window.run_until_parked();
        draw(window);
        let kind = window
            .debug_bounds("variables-create-variable-color")
            .expect("the kinds are offered");
        window.simulate_click(kind.center(), Modifiers::none());
        window.run_until_parked();
        draw(window);
        let made = window.update(|_, cx| {
            root.read_with(cx, |host, cx| {
                let session = host.canvas.read(cx).session_handle();
                let session = session.borrow();
                let doc = session.doc().expect("a document");
                doc.variables
                    .variables
                    .last()
                    .map(|variable| variable.id.clone())
                    .expect("a variable was made")
            })
        });
        let selector: &'static str =
            Box::leak(format!("variables-row-{made}-rename-field").into_boxed_str());
        assert!(
            window.debug_bounds(selector).is_some(),
            "the made variable is renamed at once"
        );
    }

    #[gpui::test]
    fn a_failed_import_says_so(cx: &mut TestAppContext) {
        // Garbage on the clipboard: the engine refuses it, and the window says so
        // instead of looking like a successful import.
        let (root, window, _closed) = open(cx);
        window.update(|_, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                "not variables at all".to_owned(),
            ));
        });
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        let import = window
            .debug_bounds("variables-dialog-import")
            .expect("the window imports");
        window.simulate_click(import.center(), Modifiers::none());
        window.run_until_parked();
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        assert!(
            window.debug_bounds("variables-dialog-message").is_some(),
            "the window says the import failed"
        );
    }

    #[gpui::test]
    fn the_export_menu_offers_every_format(cx: &mut TestAppContext) {
        // The engine writes five formats; the window's menu is their only way in.
        let (root, window, _closed) = open(cx);
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        let export = window
            .debug_bounds("variables-dialog-export")
            .expect("the window exports");
        window.simulate_click(export.center(), Modifiers::none());
        window.run_until_parked();
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(1200.0), px(900.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
        for format in ["json", "dtcg", "css", "dart", "uno"] {
            assert!(
                window
                    .debug_bounds(Box::leak(
                        format!("variables-dialog-export-{format}").into_boxed_str()
                    ))
                    .is_some(),
                "the menu offers {format}"
            );
        }
        let css = window
            .debug_bounds("variables-dialog-export-css")
            .expect("the menu offers CSS");
        window.simulate_click(css.center(), Modifiers::none());
        window.run_until_parked();
        let text = window
            .update(|_, cx| clipboard_text(cx))
            .expect("the exported CSS is on the clipboard");
        assert!(
            text.contains("--"),
            "it is custom properties, not JSON: {text}"
        );
    }
}
