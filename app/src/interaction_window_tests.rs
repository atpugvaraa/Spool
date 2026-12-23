//! Interaction tests that need a live GPUI window.
//!
//! The behaviours in here exist only once there is a real `Window` behind them:
//! which element holds keyboard focus, which nodes a key event is dispatched to,
//! and whether a click's hit test reaches the canvas at all. A plain unit test
//! cannot observe any of it, because a plain unit test holds the `Window` that
//! would do the work and then never lets it.
//!
//! So these use GPUI's own `VisualTestContext`: a real window, the real shell
//! rendered into it, and `simulate_click` / `simulate_keystrokes` driving the
//! same dispatch code the packaged app uses. A test that passes here is evidence
//! about the app, not about a stand-in for it.
//!
//! The split this file maintains:
//!
//!   * `canvas::tests` — logic that needs no window: geometry, default sizes,
//!     history depth, document and source effects. Fast, and most of the suite.
//!   * this file — the seams between that logic and GPUI. Few, and each one
//!     bought by a behaviour that was otherwise untestable.
//!
//! Two rules for adding to this file:
//!
//!   1. Assert what the user would see, not which function ran. "The object is
//!      gone and the document says so" is a test; "`delete_selected_objects` was
//!      called once" is not.
//!   2. If a test can be written without a window, it belongs in `canvas::tests`.
//!      Windows are slow, and a window test that proves something a plain test
//!      could prove is a test that will be slow for no reason.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use gpui::{
    point, px, size, AppContext, Entity, IntoElement, Modifiers, ParentElement, Styled,
    TestAppContext, VisualTestContext,
};

use crate::shell::AppShell;

/// The size the real app opens at.
///
/// Same size as the app so that a point which lands on an object in a test is a
/// point that lands on that object in the app, rather than a coincidence of the
/// test's own layout.
fn window_size() -> gpui::Size<gpui::Pixels> {
    size(px(1480.0), px(960.0))
}

/// Render the shell into the window.
///
/// `draw` is what produces the rendered frame that hit testing reads. Skipping it
/// means every `simulate_click` lands on empty space and fails in a way that
/// looks exactly like "the canvas ignores clicks" — so this is not optional
/// setup, it is part of what is under test.
fn redraw(shell: &Entity<AppShell>, window: &mut VisualTestContext) {
    window.draw(point(px(0.0), px(0.0)), window_size(), |_, _| {
        shell.clone().into_any_element()
    });
    window.run_until_parked();
}

/// The engine's tool in effect.
///
/// The toolbar drives the engine, so the toolbar's answer is the engine's.
fn read_engine_tool(shell: &Entity<AppShell>, window: &mut VisualTestContext) -> &'static str {
    window.update(|_, cx| shell.read_with(cx, |shell, _| shell.test_engine_tool(cx)))
}

/// Keystroke spelling note, since it is easy to get wrong.
///
/// `Keystroke::parse` splits modifiers on `-`, not `+`. `"cmd-z"` is the Command
/// key and the letter z; `"cmd+z"` parses as a single key literally named
/// `cmd+z`, which matches nothing and silently does nothing. The app's own
/// bindings in `main.rs` use hyphens for the same reason.
const UNDO: &str = "cmd-z";
const REDO: &str = "cmd-shift-z";

/// The engine's document nodes, in the order the engine holds them.
///
/// The engine is what the user edits now, so a test that wants to click
/// something has to ask the engine where that something is.
fn engine_nodes(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
) -> Vec<figcraft_doc::NodeId> {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            let canvas = shell.engine_canvas().read(cx);
            canvas.with_session(|session| {
                let Ok(doc) = session.doc() else {
                    return Vec::new();
                };
                doc.nodes().map(|node| node.id).collect()
            })
        })
    })
}

/// The screen point at the centre of an engine node.
///
/// The engine's own geometry: `node_quad` for the node's corners and
/// `page_to_screen` for where they land on screen. Nothing here re-derives the
/// camera.
fn engine_node_centre(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
    id: figcraft_doc::NodeId,
) -> gpui::Point<gpui::Pixels> {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            let canvas = shell.engine_canvas().read(cx);
            let session = canvas.session_handle();
            let session = session.borrow();
            let Ok(doc) = session.doc() else {
                panic!("the engine should have a document");
            };
            let quad = crate::engine::canvas::node_quad(doc, id)
                .unwrap_or_else(|| panic!("node {id:?} should have a quad"));
            let centre = quad
                .iter()
                .fold((0.0, 0.0), |(x, y), point| (x + point.x, y + point.y));
            let centre = (centre.0 / 4.0, centre.1 / 4.0);
            let at = crate::engine::canvas::page_to_screen(
                &canvas.view(),
                canvas.viewport(),
                centre.0,
                centre.1,
            );
            gpui::Point::new(px(at.x), px(at.y))
        })
    })
}

/// Click an engine node, by its index in the engine's own node list.
fn click_engine_node(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
    index: usize,
    modifiers: Modifiers,
) {
    let nodes = engine_nodes(shell, window);
    let id = *nodes
        .get(index)
        .unwrap_or_else(|| panic!("the engine document should have a node at index {index}"));
    let target = engine_node_centre(shell, window, id);
    window.simulate_click(target, modifiers);
    window.run_until_parked();
}

/// Put one rectangle in the engine's document, and frame the page.
///
/// The engine's own command, not a hand-built node: a test that assembles a
/// document by hand would be testing a document the editor never sees. The
/// page is then framed, because a click has to land somewhere on screen.
fn create_engine_rectangle(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
    x: f64,
    y: f64,
) {
    create_engine_node(
        shell,
        window,
        EngineNode {
            kind: "rectangle",
            x,
            y,
            width: 200.0,
            height: 120.0,
            name: "Rect",
        },
    );
}

/// Put one frame in the engine's document, and frame the page.
///
/// A frame and not a rectangle, because an auto layout belongs to a frame: the
/// engine refuses one on anything else, and the panel says so rather than
/// offering a control the engine would turn down.
fn create_engine_frame(shell: &Entity<AppShell>, window: &mut VisualTestContext, x: f64, y: f64) {
    create_engine_node(
        shell,
        window,
        EngineNode {
            kind: "frame",
            x,
            y,
            width: 320.0,
            height: 200.0,
            name: "Row",
        },
    );
}

/// A node the engine is asked to make.
struct EngineNode {
    kind: &'static str,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    name: &'static str,
}

/// Put one node of the engine's own making in the document.
fn create_engine_node(shell: &Entity<AppShell>, window: &mut VisualTestContext, node: EngineNode) {
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.engine_canvas().update(cx, |canvas, cx| {
                canvas.run_engine_command(
                    "node.create",
                    serde_json::json!({
                        "type": node.kind,
                        "x": node.x,
                        "y": node.y,
                        "width": node.width,
                        "height": node.height,
                        "name": node.name
                    }),
                    cx,
                );
                canvas.zoom_to_fit(cx);
            });
        });
    });
    window.run_until_parked();
}

/// The auto layout the engine's document holds for the selected layer.
fn engine_selected_layout(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
) -> Option<figcraft_doc::AutoLayout> {
    let selection = engine_selection(shell, window);
    let id = *selection.first()?;
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            let canvas = shell.engine_canvas().read(cx);
            canvas.with_session(|session| {
                let doc = session.doc().ok()?;
                doc.node(id)?.layout.clone()
            })
        })
    })
}

/// A point on the engine's page, in page coordinates.
///
/// The engine's own geometry: the page's bounds, in screen space, and a corner
/// of it. A click there is a click on empty page, which is what the creation
/// tests need.
fn empty_engine_point(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
) -> gpui::Point<gpui::Pixels> {
    engine_page_point(shell, window, 0.0, 0.0)
}

/// A point on the engine's page, named in the page's own coordinates.
///
/// The view's centre is the page's origin by default, so `(0, 0)` is the
/// middle of the canvas and a page coordinate is a position in the document
/// rather than a position on the screen — which is what a test that wants to
/// click "somewhere else on the page" needs.
fn engine_page_point(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
    x: f64,
    y: f64,
) -> gpui::Point<gpui::Pixels> {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            let canvas = shell.engine_canvas().read(cx);
            let at = crate::engine::canvas::page_to_screen(&canvas.view(), canvas.viewport(), x, y);
            gpui::Point::new(px(at.x), px(at.y))
        })
    })
}

/// The characters of the last text node in the engine's document.
fn engine_last_text(shell: &Entity<AppShell>, window: &mut VisualTestContext) -> Option<String> {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            let canvas = shell.engine_canvas().read(cx);
            canvas.with_session(|session| {
                let doc = session.doc().ok()?;
                doc.nodes()
                    .filter_map(|node| node.kind.text().map(|text| text.characters.clone()))
                    .last()
            })
        })
    })
}

/// The characters of every text node in the engine's document.
fn engine_texts(shell: &Entity<AppShell>, window: &mut VisualTestContext) -> Vec<String> {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            let canvas = shell.engine_canvas().read(cx);
            canvas.with_session(|session| {
                let Ok(doc) = session.doc() else {
                    return Vec::new();
                };
                doc.nodes()
                    .filter_map(|node| node.kind.text().map(|text| text.characters.clone()))
                    .collect()
            })
        })
    })
}

/// Whether the engine is editing text.
fn engine_is_editing_text(shell: &Entity<AppShell>, window: &mut VisualTestContext) -> bool {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            shell.engine_canvas().read(cx).is_editing_text()
        })
    })
}

/// The engine's selection.
fn engine_selection(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
) -> Vec<figcraft_doc::NodeId> {
    window
        .update(|_, cx| shell.read_with(cx, |shell, _| shell.engine_canvas().read(cx).selection()))
}

/// Whether the ENGINE canvas holds the keyboard focus.
///
/// The retired canvas's focus is a different question now: the canvas the user
/// clicks is the engine's, and a shortcut only reaches the engine if the
/// engine's canvas is the focused element.
fn engine_canvas_holds_focus(shell: &Entity<AppShell>, window: &mut VisualTestContext) -> bool {
    window.update(|window, cx| {
        shell.read_with(cx, |shell, _| {
            shell.engine_canvas().read(cx).has_focus(window)
        })
    })
}

/// How many undo steps the engine's history holds.
fn engine_undo_len(shell: &Entity<AppShell>, window: &mut VisualTestContext) -> usize {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            let canvas = shell.engine_canvas().read(cx);
            let session = canvas.session_handle();
            let session = session.borrow();
            session.ds().map(|ds| ds.history.undo.len()).unwrap_or(0)
        })
    })
}

/// The view's zoom and centre.
fn engine_view(shell: &Entity<AppShell>, window: &mut VisualTestContext) -> (f64, f64, f64) {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, cx| {
            shell.engine_canvas().read(cx).with_session(|session| {
                let ds = session.ds().expect("a document");
                (ds.view.zoom, ds.view.cx, ds.view.cy)
            })
        })
    })
}

/// One wheel notch over `at`, in lines.
fn wheel(
    window: &mut VisualTestContext,
    at: gpui::Point<gpui::Pixels>,
    dy: f32,
    modifiers: Modifiers,
) {
    window.simulate_event(gpui::ScrollEvent {
        position: at,
        delta: gpui::ScrollDelta::Lines(gpui::point(0.0, dy)),
        modifiers,
        touch_phase: gpui::TouchPhase::Moved,
        source: gpui::ScrollSource::Pointer,
    });
    window.run_until_parked();
}

/// A shell in a real window, already rendered, ready to receive events.
///
/// Takes the context and returns the shell plus a reborrowable handle, because
/// `add_window_view` lends out the window for as long as the test lives and a
/// helper cannot hold that borrow across the calls that follow.
fn open_shell(cx: &mut TestAppContext) -> (Entity<AppShell>, &mut VisualTestContext) {
    // The application installs the engine's keymap in `lifecycle::install`, which
    // a test does not run. Installing it here keeps the test window the same
    // shape as the real one: without it a shortcut would go nowhere, and the
    // test would be measuring the absence of a binding rather than the
    // behaviour it claims to test.
    cx.update(|app| {
        app.bind_keys(crate::engine::keymap::bindings(
            figcraft_engine::keymap::Platform::current(),
        ));
    });
    let (shell, window) =
        crate::engine::ui::test_window(cx, |_, cx| AppShell::new_with_project(None, cx));
    redraw(&shell, window);
    (shell, window)
}

/// A session with one page and one frame on it.
///
/// The engine's own document, so the panel is looking at the document an
/// editor would really hold.
fn session_with_a_frame() -> (
    std::rc::Rc<std::cell::RefCell<figcraft_engine::Session>>,
    u64,
) {
    let mut doc = figcraft_doc::Document::new("Project");
    // The document opens with a page of its own; the frame goes on that one,
    // which is the page the engine opens the document on.
    let page = doc.pages[0];
    let frame = doc
        .create(
            page,
            figcraft_doc::NodeKind::Frame,
            "Hero",
            0.0,
            0.0,
            560.0,
            460.0,
        )
        .expect("a frame");
    let session = std::rc::Rc::new(std::cell::RefCell::new(
        figcraft_engine::Session::with_document(doc),
    ));
    (session, frame.0)
}

/// The layers panel draws the project's layers.
///
/// The panel builds the rows and windows them against the box it measured, so
/// a row that is built is not yet a row that is drawn: the list has to have a
/// height for the rows to be inside it. This is that height, from the user's
/// side: the project's frame is in the list, the list is on screen, and the
/// frame is drawn in it.
#[gpui::test]
fn the_layers_panel_draws_the_projects_layers(cx: &mut TestAppContext) {
    let (session, frame) = session_with_a_frame();
    let (panel, window) = crate::engine::ui::test_window(cx, {
        let session = session.clone();
        move |_, cx| crate::engine::layers::LayersPanel::new(session, cx)
    });
    // A few frames: the panel measures its list during the first paint and
    // draws the rows against that measurement in the next one.
    for _ in 0..3 {
        window.draw(point(px(0.0), px(0.0)), window_size(), |_, _| {
            panel.clone().into_any_element()
        });
        window.run_until_parked();
    }

    let list = window
        .debug_bounds("layers-list")
        .expect("the layers list is laid out");
    assert!(
        list.size.height > px(0.0),
        "the layers list has no height, so nothing can be drawn in it: {list:?}"
    );

    // The frame is one of the layers the panel is listing.
    let (rows, viewport, offset) =
        window.update(|_, cx| panel.read_with(cx, |panel, _| panel.test_listing()));
    assert_eq!(
        rows,
        vec![figcraft_doc::NodeId(frame)],
        "the panel lists the project's frame"
    );

    // And the frame is drawn, in the list, where a pointer would find it.
    let selector: &'static str =
        Box::leak(format!("layers-row-{frame}").into_boxed_str()) as &'static str;
    let row = window
        .debug_bounds(selector)
        .expect("the project's frame is drawn as a row");
    assert!(
        row.size.height > px(0.0),
        "the row is drawn with no height: {row:?}"
    );
    assert!(
        row.origin.y >= list.origin.y && row.bottom() <= list.bottom(),
        "the row is drawn inside the list: row {row:?} list {list:?}"
    );

    let viewport = viewport.expect("the panel measured the box it draws rows in");
    let hit = viewport
        .row_at(
            f32::from(row.center().x),
            f32::from(row.center().y),
            offset,
            rows.len(),
        )
        .expect("a pointer over the drawn row lands on a row");
    assert_eq!(
        rows[hit],
        figcraft_doc::NodeId(frame),
        "the row that is drawn is the row that is hit"
    );
}

/// A canvas and an Inspector over one session, in a window.
///
/// The Inspector is attached to the canvas the way the shell attaches it, so
/// the two read the one session an editor has.
fn open_canvas_and_inspector(
    cx: &mut TestAppContext,
    session: std::rc::Rc<std::cell::RefCell<figcraft_engine::Session>>,
) -> (
    Entity<crate::engine::canvas::EngineCanvas>,
    Entity<crate::inspector::Inspector>,
    &mut VisualTestContext,
) {
    let (root, window) = crate::engine::ui::test_window(cx, move |_, cx| {
        let engine = cx.new(|cx| crate::engine::canvas::EngineCanvas::from_handle(session, cx));
        let inspector = cx.new(|_| crate::inspector::Inspector::new());
        inspector.update(cx, |inspector, cx| {
            inspector.set_engine_canvas(engine.clone(), cx);
        });
        struct Both(
            Entity<crate::engine::canvas::EngineCanvas>,
            Entity<crate::inspector::Inspector>,
        );
        impl gpui::Render for Both {
            fn render(
                &mut self,
                _window: &mut gpui::Window,
                _cx: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                gpui::div()
                    .flex()
                    .size_full()
                    .child(self.0.clone())
                    .child(self.1.clone())
            }
        }
        Both(engine, inspector)
    });
    let engine = window.update(|_, cx| root.read_with(cx, |both, _| both.0.clone()));
    let inspector = window.update(|_, cx| root.read_with(cx, |both, _| both.1.clone()));
    window.draw(point(px(0.0), px(0.0)), window_size(), |_, _| {
        root.clone().into_any_element()
    });
    window.run_until_parked();
    (engine, inspector, window)
}

/// The Inspector shows the layer the canvas has selected.
///
/// The canvas draws its selection overlay from the engine's session, and the
/// Inspector shows the properties of what the engine has selected. They are
/// the same fact, so a click that selects a layer must leave both of them
/// talking about that layer.
#[gpui::test]
fn the_inspector_shows_the_layer_the_canvas_selected(cx: &mut TestAppContext) {
    let (session, frame) = session_with_a_frame();
    let (engine, inspector, window) = open_canvas_and_inspector(cx, session);

    // Click the frame on the canvas.
    let canvas = window
        .debug_bounds("engine-canvas")
        .expect("the engine canvas is laid out");
    let centre = canvas.center();
    window.simulate_click(centre, Modifiers::none());
    window.run_until_parked();

    let canvas_selection = window.update(|_, cx| engine.read(cx).selection());
    assert_eq!(
        canvas_selection,
        vec![figcraft_doc::NodeId(frame)],
        "the canvas selected the frame that was clicked"
    );

    let shown = window.update(|_, cx| inspector.read(cx).selected_objects(cx));
    assert_eq!(shown.len(), 1, "the Inspector shows one layer: {shown:?}");
    assert_eq!(
        shown[0].id,
        figcraft_doc::NodeId(frame),
        "the Inspector shows the layer the canvas outlined, not another one"
    );
    assert_eq!(shown[0].name, "Hero", "and it is that layer's name");
    assert_eq!(shown[0].kind, "Frame", "and that layer's kind");
}

#[gpui::test]
fn the_layout_panel_changes_the_engines_document(cx: &mut TestAppContext) {
    // The whole chain, driven by real events and nothing stubbed at the seams:
    //
    //   click the panel's control -> the Inspector's command -> the engine's
    //   session -> the engine's document
    //
    // A frame is what an auto layout belongs to, so the test drives a frame.
    let (shell, window) = open_shell(cx);
    create_engine_frame(&shell, window, 40.0, 40.0);
    click_engine_node(&shell, window, 1, Modifiers::none());
    assert_eq!(
        engine_selection(&shell, window).len(),
        1,
        "the frame should be selected for the panel to show"
    );

    // A frame with no auto layout is offered one, rather than a control that
    // would set a gap on a layout that is not there.
    redraw(&shell, window);
    let add = window
        .debug_bounds("inspector-layout-add")
        .expect("the panel offers to add an auto layout");
    window.simulate_click(add.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        engine_selected_layout(&shell, window).is_some(),
        "the engine's document holds an auto layout after the panel added one"
    );

    // The direction is the panel's own control, and the engine's document is
    // what it has to change.
    let history_before = engine_undo_len(&shell, window);
    let vertical = window
        .debug_bounds("inspector-layout-direction-0")
        .expect("the panel offers the vertical direction");
    window.simulate_click(vertical.center(), Modifiers::none());
    window.run_until_parked();

    let layout = engine_selected_layout(&shell, window).expect("the frame still has its layout");
    assert_eq!(
        layout.mode,
        figcraft_doc::LayoutMode::Vertical,
        "the engine's document holds the direction the panel set"
    );
    assert_eq!(
        engine_undo_len(&shell, window),
        history_before + 1,
        "one click on the panel is one history entry"
    );
}

#[gpui::test]
fn a_mixed_selection_shows_mixed_in_the_layout_panel(cx: &mut TestAppContext) {
    // Two frames, each with an auto layout, and one gap different from the
    // other: a disagreement about the gap and agreement about everything else.
    // The panel has to say which is which.
    let session = session_with_two_frames();
    let (engine, inspector, window) = open_canvas_and_inspector(cx, session.0);
    let frames = session.1;

    // Select both of them.
    window.update(|_, cx| {
        engine.update(cx, |canvas, cx| {
            canvas.run_engine_command(
                "select.set",
                serde_json::json!({ "ids": frames.iter().map(|id| id.0).collect::<Vec<_>>() }),
                cx,
            );
        });
    });
    window.run_until_parked();
    assert_eq!(
        window.update(|_, cx| engine.read(cx).selection().len()),
        2,
        "both frames should be selected"
    );

    let words = window
        .update(|_, cx| inspector.update(cx, |inspector, cx| inspector.test_layout_words(cx)));
    assert_eq!(
        words.first().map(String::as_str),
        Some("Mixed"),
        "the panel says the two frames disagree about the gap: {words:?}"
    );

    // And the panel draws the layout rows, so the word it says is on the
    // screen rather than in a model nobody looks at.
    window.draw(
        point(px(0.0), px(0.0)),
        size(px(300.0), px(900.0)),
        |_, _| inspector.clone().into_any_element(),
    );
    window.run_until_parked();
    assert!(
        window.debug_bounds("inspector-layout-gap-mode").is_some(),
        "the panel draws the layout rows rather than a note about them"
    );
}

/// Render the shell at `size`, the window's own size too: a narrow layout is
/// read from the window's viewport, and hit testing from the drawn frame, so the
/// two must agree.
fn redraw_at(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
    size: gpui::Size<gpui::Pixels>,
) {
    window.update(|window, cx| {
        window.resize(size);
        window.bounds_changed(cx);
    });
    window.draw(point(px(0.0), px(0.0)), size, |_, _| {
        shell.clone().into_any_element()
    });
    window.run_until_parked();
}

#[gpui::test]
fn a_narrow_window_shows_one_panel_at_a_time(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    assert!(
        window.debug_bounds("left-sidebar").is_some(),
        "wide: the left panel sits beside the canvas"
    );
    assert!(
        window.debug_bounds("mobile-panels").is_none(),
        "wide: no strip of panel buttons"
    );
    redraw_at(&shell, window, size(px(700.0), px(900.0)));
    assert!(
        window.debug_bounds("left-sidebar").is_none(),
        "narrow: no panel until its button asks"
    );
    let layers = window
        .debug_bounds("mobile-panel-left")
        .expect("narrow: the layers button");
    window.simulate_click(layers.center(), Modifiers::none());
    window.run_until_parked();
    redraw_at(&shell, window, size(px(700.0), px(900.0)));
    assert!(
        window.debug_bounds("left-sidebar").is_some(),
        "the layers button opens the left panel"
    );
    let panel = window.update(|_, cx| shell.read_with(cx, |shell, _| shell.test_mobile_panel()));
    assert_eq!(
        panel,
        Some(crate::engine::state::MobilePanel::Left),
        "the left panel is the one shown"
    );
    let design = window
        .debug_bounds("mobile-panel-right")
        .expect("narrow: the design button");
    window.simulate_click(design.center(), Modifiers::none());
    window.run_until_parked();
    redraw_at(&shell, window, size(px(700.0), px(900.0)));
    let panel = window.update(|_, cx| shell.read_with(cx, |shell, _| shell.test_mobile_panel()));
    assert_eq!(
        panel,
        Some(crate::engine::state::MobilePanel::Right),
        "the design button opens the design panel"
    );
    assert!(
        window.debug_bounds("left-sidebar").is_none(),
        "one panel at a time: the design panel replaced the layers one"
    );
    // Wide again: both panels return and the strip goes.
    redraw_at(&shell, window, size(px(1480.0), px(960.0)));
    assert!(window.debug_bounds("left-sidebar").is_some());
    assert!(window.debug_bounds("mobile-panels").is_none());
}

#[gpui::test]
fn the_layout_settings_group_the_advanced_options(cx: &mut TestAppContext) {
    // The reference groups the layout's advanced settings in one popover: the
    // strokes, the canvas stacking, and the text baselines. The panel has to
    // show them as that group rather than as chips on the layout's own rows.
    let (shell, window) = open_shell(cx);
    create_engine_frame(&shell, window, 40.0, 40.0);
    click_engine_node(&shell, window, 1, Modifiers::none());
    redraw(&shell, window);
    let add = window
        .debug_bounds("inspector-layout-add")
        .expect("the panel offers to add an auto layout");
    window.simulate_click(add.center(), Modifiers::none());
    window.run_until_parked();
    // A horizontal stack is the flow that can align text baselines.
    redraw(&shell, window);
    let horizontal = window
        .debug_bounds("inspector-layout-direction-1")
        .expect("the panel offers the horizontal direction");
    window.simulate_click(horizontal.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    // The advanced settings open from their chip, as one grouped popover.
    let settings = window
        .debug_bounds("inspector-layout-settings")
        .expect("the panel shows the settings chip");
    window.simulate_click(settings.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    for (selector, what) in [
        ("inspector-layout-strokes", "the strokes setting"),
        ("inspector-layout-reverse", "the canvas stacking setting"),
        ("inspector-layout-baselines", "the text baselines setting"),
    ] {
        assert!(
            window.debug_bounds(selector).is_some(),
            "the settings popover groups {what}"
        );
    }
    // They are in the popover, not rows of the panel behind it: the card holds them.
    let card = window
        .debug_bounds("popover-card")
        .expect("the settings popover is drawn");
    for selector in [
        "inspector-layout-strokes",
        "inspector-layout-reverse",
        "inspector-layout-baselines",
    ] {
        let row = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("{selector} is drawn"));
        assert!(
            card.contains(&row.center()),
            "{selector} is inside the settings popover"
        );
    }
    // The chip closes it again, and the grouped rows go with it.
    let settings = window
        .debug_bounds("inspector-layout-settings")
        .expect("the chip is still there");
    window.simulate_click(settings.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        window.debug_bounds("inspector-layout-baselines").is_none(),
        "the text baselines live in the popover, not on the panel's own rows"
    );
}

/// A session with two frames, each with an auto layout, and one gap of its
/// own.
fn session_with_two_frames() -> (
    std::rc::Rc<std::cell::RefCell<figcraft_engine::Session>>,
    Vec<figcraft_doc::NodeId>,
) {
    let mut doc = figcraft_doc::Document::new("Project");
    let page = doc.pages[0];
    let first = doc
        .create(
            page,
            figcraft_doc::NodeKind::Frame,
            "First",
            0.0,
            0.0,
            320.0,
            200.0,
        )
        .expect("a frame");
    let second = doc
        .create(
            page,
            figcraft_doc::NodeKind::Frame,
            "Second",
            400.0,
            0.0,
            320.0,
            200.0,
        )
        .expect("a frame");
    let session = std::rc::Rc::new(std::cell::RefCell::new(
        figcraft_engine::Session::with_document(doc),
    ));
    {
        let mut session = session.borrow_mut();
        for id in [first.0, second.0] {
            session
                .execute("layout.add", &serde_json::json!({ "ids": [id] }))
                .expect("the frame gets an auto layout");
        }
        // One of them gets a gap of its own, so the two disagree about it.
        session
            .execute(
                "node.set",
                &serde_json::json!({ "ids": [second.0], "props": { "gap": 24.0 } }),
            )
            .expect("the second frame gets its gap");
    }
    (session, vec![first, second])
}

/// Save the front file into a scratch one, which says where it went.
fn raise_a_message(shell: &Entity<AppShell>, window: &mut VisualTestContext, name: &str) {
    let to = std::env::temp_dir().join(format!("spool-{name}-{}.figcraft", std::process::id()));
    window.simulate_keystrokes("cmd-s");
    window.run_until_parked();
    window.simulate_new_path_selection(|_| Some(to.clone()));
    redraw(shell, window);
    let _ = std::fs::remove_file(&to);
}

#[gpui::test]
fn a_status_message_shows_then_expires(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    // The canvas takes the keyboard, as after any click on it.
    let canvas = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out");
    window.simulate_click(canvas.center(), Modifiers::none());
    window.run_until_parked();
    raise_a_message(&shell, window, "status");
    let message = window.update(|_, cx| shell.read_with(cx, |shell, _| shell.status_message()));
    let message = message.expect("the status is raised");
    assert!(message.0.starts_with("Saved to "), "{message:?}");
    // Two draws: the frame it is raised in, then the one that starts its clock.
    redraw(&shell, window);
    redraw(&shell, window);
    window.update(|_, cx| shell.update(cx, |shell, _| shell.test_age_status()));
    redraw(&shell, window);
    let message = window.update(|_, cx| shell.read_with(cx, |shell, _| shell.status_message()));
    assert_eq!(message, None, "and it expires after its seconds");
}

/// A background command that needs no server finishes at once, and its
/// completion runs with the engine's result.
#[gpui::test]
fn a_background_command_that_finishes_runs_its_completion(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let result = std::rc::Rc::new(std::cell::Cell::new(None));
    window.update(|_, cx| {
        let result = std::rc::Rc::clone(&result);
        shell.update(cx, |shell, cx| {
            shell.test_run_background(
                "select.all",
                serde_json::json!({}),
                Box::new(move |_, _, value| result.set(Some(value))),
                cx,
            );
        });
    });
    assert!(
        result.take().is_some(),
        "the completion ran with the command's result"
    );
    let waiting =
        window.update(|_, cx| shell.read_with(cx, |shell, _| shell.test_waiting_for("select.all")));
    assert!(!waiting, "a finished command is not left waiting");
}

/// A background command that fails reports it and runs no completion: a
/// completion is for a result, and an error is not one.
#[gpui::test]
fn a_failed_background_command_says_so(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let ran = std::rc::Rc::new(std::cell::Cell::new(false));
    window.update(|_, cx| {
        let ran = std::rc::Rc::clone(&ran);
        shell.update(cx, |shell, cx| {
            // A server command with no server connected: the engine refuses it.
            shell.test_run_background(
                "plugin.directory.list",
                serde_json::json!({ "server": "https://example.invalid" }),
                Box::new(move |_, _, _| ran.set(true)),
                cx,
            );
        });
    });
    assert!(!ran.get(), "a failed command runs no completion");
    let message = window.update(|_, cx| shell.read_with(cx, |shell, _| shell.status_message()));
    let (message, failed) = message.expect("the failure is reported");
    assert!(failed, "it reads as a failure");
    assert!(message.contains("plugin.directory.list"), "{message}");
}

#[gpui::test]
fn a_failed_pending_open_says_so(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.queue_open(crate::engine::pending_open::PendingOpen {
                label: "broken.spool".to_owned(),
                params: serde_json::json!({}),
                command: "nonsense.command",
                target: None,
            });
            cx.notify();
        });
    });
    redraw(&shell, window);
    redraw(&shell, window);
    let message = window.update(|_, cx| shell.read_with(cx, |shell, _| shell.status_message()));
    let (message, failed) = message.expect("the failure is reported");
    assert!(failed, "it reads as a failure");
    assert!(message.contains("broken.spool"), "{message}");
}

#[gpui::test]
fn a_canvas_import_lands_in_its_target_document(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let (before, target) = window.update(|_, cx| {
        shell.read_with(cx, |shell, cx| {
            let session = shell.engine_canvas().read(cx).session_handle();
            let session = session.borrow();
            let ds = session.ds().expect("a document");
            (
                ds.doc.nodes().count(),
                crate::engine::pending_open::ImportTarget {
                    uid: ds.uid,
                    page: ds.page,
                    name: ds.doc.name.clone(),
                },
            )
        })
    });
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.queue_open(crate::engine::pending_open::PendingOpen {
                label: "dropped".to_owned(),
                params: serde_json::json!({"x": 10, "y": 10, "width": 20, "height": 20}),
                command: "shape.rectangle",
                target: Some(target),
            });
            cx.notify();
        });
    });
    redraw(&shell, window);
    redraw(&shell, window);
    let after = engine_nodes(&shell, window).len();
    assert!(after > before, "the import ran in its target document");
}

#[gpui::test]
fn an_import_with_no_destination_says_so(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let before = engine_nodes(&shell, window).len();
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.queue_open(crate::engine::pending_open::PendingOpen {
                label: "dropped".to_owned(),
                params: serde_json::json!({"x": 10, "y": 10, "width": 20, "height": 20}),
                command: "shape.rectangle",
                target: Some(crate::engine::pending_open::ImportTarget {
                    uid: 999_999,
                    page: figcraft_doc::NodeId(1),
                    name: "gone".to_owned(),
                }),
            });
            cx.notify();
        });
    });
    redraw(&shell, window);
    redraw(&shell, window);
    assert_eq!(
        engine_nodes(&shell, window).len(),
        before,
        "nothing was imported"
    );
    let message = window.update(|_, cx| shell.read_with(cx, |shell, _| shell.status_message()));
    let (message, failed) = message.expect("the cancel is reported");
    assert!(failed);
    assert!(message.contains("destination document"), "{message}");
}

#[gpui::test]
fn copying_a_text_layer_mirrors_it_to_the_system_clipboard(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    create_engine_node(
        &shell,
        window,
        EngineNode {
            kind: "text",
            x: 40.0,
            y: 40.0,
            width: 120.0,
            height: 30.0,
            name: "Copy me",
        },
    );
    let id = engine_nodes(&shell, window)[1];
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.engine_canvas().update(cx, |canvas, cx| {
                canvas.run_engine_command(
                    "node.set",
                    serde_json::json!({"ids": [id.0], "props": {"characters": "Mirrored text"}}),
                    cx,
                );
            });
        });
    });
    click_engine_node(&shell, window, 1, Modifiers::none());
    window.simulate_keystrokes("cmd-c");
    window.run_until_parked();
    let copied = window.update(|_, cx| {
        cx.read_from_clipboard().and_then(|item| {
            item.entries.into_iter().find_map(|entry| match entry {
                gpui::ClipboardEntry::String(string) => Some(string.text),
                _ => None,
            })
        })
    });
    assert_eq!(
        copied.as_deref(),
        Some("Mirrored text"),
        "the copied text layer is on the system clipboard"
    );
}

#[gpui::test]
fn both_panels_are_fitted_to_the_window(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let left = window.update(|_, cx| shell.read_with(cx, |shell, _| shell.test_left_width()));
    assert_eq!(
        left, 240.0,
        "the left panel takes the least the fitting model gives it"
    );
}

#[gpui::test]
fn a_copy_as_request_reaches_the_system_clipboard(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    create_engine_node(
        &shell,
        window,
        EngineNode {
            kind: "text",
            x: 40.0,
            y: 40.0,
            width: 120.0,
            height: 30.0,
            name: "Copy me",
        },
    );
    let id = engine_nodes(&shell, window)[1];
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.engine_canvas().update(cx, |canvas, cx| {
                canvas.run_engine_command(
                    "node.set",
                    serde_json::json!({"ids": [id.0], "props": {"characters": "Copied as text"}}),
                    cx,
                );
            });
            {
                let canvas = shell.engine_canvas().read(cx);
                let session = canvas.session_handle();
                session
                    .borrow_mut()
                    .ui_requests
                    .push(figcraft_engine::UiRequest {
                        kind: "edit.copyAsText".to_owned(),
                        data: serde_json::json!({}),
                    });
            }
            shell.test_run_engine_command("select.set", serde_json::json!({"ids": [id.0]}), cx);
        });
    });
    let copied = window.update(|_, cx| {
        cx.read_from_clipboard().and_then(|item| {
            item.entries.into_iter().find_map(|entry| match entry {
                gpui::ClipboardEntry::String(string) => Some(string.text),
                _ => None,
            })
        })
    });
    assert_eq!(copied.as_deref(), Some("Copied as text"));
}

#[gpui::test]
fn an_autosave_checkpoints_the_document(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    // Autosave checkpoints only when the preference is on.
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.test_run_engine_command("pref.autoSave", serde_json::json!({"on": true}), cx);
        });
    });
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    // The first tick only starts the clock.
    redraw(&shell, window);
    window.update(|_, cx| shell.update(cx, |shell, cx| shell.test_age_autosave(cx)));
    redraw(&shell, window);
    let versions = window.update(|_, cx| {
        shell.read_with(cx, |shell, cx| {
            let session = shell.engine_canvas().read(cx).session_handle();
            let versions = session
                .borrow()
                .ds()
                .map(|ds| ds.versions.len())
                .unwrap_or(0);
            versions
        })
    });
    assert_eq!(versions, 1, "the changed document got a checkpoint");
}

#[gpui::test]
fn copy_as_svg_and_png_reach_the_clipboard(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    let id = engine_nodes(&shell, window)[1];
    let ask = |shell: &Entity<AppShell>, window: &mut VisualTestContext, kind: &str| {
        window.update(|_, cx| {
            shell.update(cx, |shell, cx| {
                {
                    let canvas = shell.engine_canvas().read(cx);
                    let session = canvas.session_handle();
                    session
                        .borrow_mut()
                        .ui_requests
                        .push(figcraft_engine::UiRequest {
                            kind: kind.to_owned(),
                            data: serde_json::json!({}),
                        });
                }
                shell.test_run_engine_command("select.set", serde_json::json!({"ids": [id.0]}), cx);
            });
        });
    };
    ask(&shell, window, "edit.copyAsSvg");
    let svg = window.update(|_, cx| {
        cx.read_from_clipboard().and_then(|item| {
            item.entries.into_iter().find_map(|entry| match entry {
                gpui::ClipboardEntry::String(string) => Some(string.text),
                _ => None,
            })
        })
    });
    assert!(
        svg.as_deref().unwrap_or_default().contains("<svg"),
        "the SVG reached the clipboard: {svg:?}"
    );
    ask(&shell, window, "edit.copyAsPng");
    let png = window
        .update(|_, cx| {
            cx.read_from_clipboard().and_then(|item| {
                item.entries.into_iter().find_map(|entry| match entry {
                    gpui::ClipboardEntry::Image(image) => Some(image.bytes),
                    _ => None,
                })
            })
        })
        .expect("the PNG reached the clipboard");
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "it is PNG-encoded");
}

#[gpui::test]
fn a_control_inspect_answers_from_the_shell(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let reply = window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.test_control(r#"{"id":1,"method":"ui.inspect"}"#, cx)
        })
    });
    let reply = reply.expect("inspect answers");
    assert_eq!(reply["id"], serde_json::json!(1));
    assert_eq!(reply["ok"], serde_json::json!(true));
    assert_eq!(reply["result"]["tool"], serde_json::json!("move"));
    assert!(reply["result"]["panels"]["right"].is_number());
}

#[gpui::test]
fn a_control_ui_set_home_opens_and_leaves_home(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let inspect = |window: &mut gpui::VisualTestContext, line: &str| {
        window.update(|_, cx| shell.update(cx, |shell, cx| shell.test_control(line, cx)))
    };
    let home = |reply: Option<serde_json::Value>| reply.expect("answers")["result"]["home"].clone();
    let before = home(inspect(window, r#"{"id":1,"method":"ui.inspect"}"#));
    inspect(
        window,
        r#"{"id":2,"method":"ui.set","params":{"home":true}}"#,
    );
    let open = home(inspect(window, r#"{"id":3,"method":"ui.inspect"}"#));
    inspect(
        window,
        r#"{"id":4,"method":"ui.set","params":{"home":false}}"#,
    );
    let closed = home(inspect(window, r#"{"id":5,"method":"ui.inspect"}"#));
    assert_eq!(before, serde_json::json!(false));
    assert_eq!(open, serde_json::json!(true));
    assert_eq!(closed, serde_json::json!(false));
}

#[gpui::test]
fn home_lists_the_open_documents(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.test_control(r#"{"id":1,"method":"ui.set","params":{"home":true}}"#, cx)
        })
    });
    window.run_until_parked();
    assert!(
        window.debug_bounds("home-open-doc-0").is_some(),
        "the session's document is listed under Open files"
    );
}

#[gpui::test]
fn a_control_input_batch_is_queued(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let reply = window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.test_control(
                r#"{"id":2,"method":"ui.input","params":{"events":[{"move":[10,20]}]}}"#,
                cx,
            )
        })
    });
    assert!(
        reply.is_none(),
        "input is acknowledged when a frame takes it, not by the call"
    );
    let queued = window.update(|_, cx| shell.read_with(cx, |shell, _| shell.test_queued_input()));
    assert_eq!(queued, 1);
}

#[gpui::test]
fn a_queued_input_batch_is_played_and_acknowledged(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let at = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out")
        .center();
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let line = format!(
                r#"{{"id":7,"method":"ui.input","params":{{"events":[{{"move":[{},{}]}}]}}}}"#,
                f32::from(at.x),
                f32::from(at.y)
            );
            assert!(shell.test_control(&line, cx).is_none());
        });
    });
    redraw(&shell, window);
    let replies = window.update(|_, cx| shell.update(cx, |shell, _| shell.test_outbox()));
    assert_eq!(replies.len(), 1, "the batch is acknowledged");
    assert_eq!(replies[0].id, serde_json::json!(7));
    assert_eq!(replies[0].result, Ok(serde_json::json!({"queued": 1})));
}

#[gpui::test]
fn a_status_message_joins_the_notice_log(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let canvas = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out");
    window.simulate_click(canvas.center(), Modifiers::none());
    window.run_until_parked();
    raise_a_message(&shell, window, "notice");
    let unread =
        window.update(|_, cx| shell.read_with(cx, |shell, _| shell.test_notices().unread()));
    assert_eq!(unread, 1, "the status message is kept in the log");
    // The bell opens the list; closing it marks the message read.
    let bell = window
        .debug_bounds("alerts-button")
        .expect("the bell is in the top bar");
    window.simulate_click(bell.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        window.debug_bounds("alerts-list").is_some(),
        "the bell opens the list"
    );
    assert!(
        window.debug_bounds("alert-0").is_some(),
        "the message is listed"
    );
    window.simulate_click(bell.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    let unread =
        window.update(|_, cx| shell.read_with(cx, |shell, _| shell.test_notices().unread()));
    assert_eq!(unread, 0, "closing the list marks it read");
    assert!(window.debug_bounds("alerts-list").is_none());
}

#[gpui::test]
fn a_place_queue_paints_over_the_canvas(cx: &mut TestAppContext) {
    // The queue's paint draws no element (it paints paths and a badge), so this pins the
    // mount's guard and that the paint runs: a redraw with a queue under the pointer must
    // not fail, and clearing it must take the overlay away.
    let (shell, window) = open_shell(cx);
    let at = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out")
        .center();
    window.simulate_mouse_move(at, None, Modifiers::none());
    window.run_until_parked();
    let uid = window.update(|_, cx| {
        shell.read_with(cx, |shell, cx| {
            shell
                .engine_canvas()
                .read(cx)
                .with_session(|session| session.ds().map(|ds| ds.uid).ok())
        })
    });
    let Some(uid) = uid else {
        panic!("the shell has a document");
    };
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let canvas = shell.engine_canvas().clone();
            canvas.update(cx, |canvas, cx| {
                let queue = crate::engine::canvas::place_queue::PlaceQueue::new(
                    uid,
                    vec![serde_json::json!({ "path": "/tmp/one.png" })],
                );
                assert!(queue.is_some(), "a queue is made");
                canvas.set_placing(queue, cx);
                assert!(canvas.test_placing(), "the canvas holds the queue");
            });
        });
    });
    redraw(&shell, window);
    let placing = |shell: &Entity<AppShell>, window: &mut VisualTestContext| {
        window.update(|_, cx| {
            shell.read_with(cx, |shell, cx| {
                shell.engine_canvas().read(cx).test_placing()
            })
        })
    };
    assert!(placing(&shell, window), "the paint kept the queue");
    assert!(
        window.debug_bounds("place-queue-banner").is_some(),
        "the banner is over the canvas"
    );
    // A file that cannot be imported keeps the queue, as the reference keeps it on a failure.
    let all = window
        .debug_bounds("place-queue-all")
        .expect("the banner offers Place all");
    window.simulate_click(all.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(placing(&shell, window), "a failed import keeps the queue");
    let cancel = window
        .debug_bounds("place-queue-cancel")
        .expect("the banner offers Cancel");
    window.simulate_click(cancel.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(!placing(&shell, window), "Cancel drops the queue");
    assert!(window.debug_bounds("place-queue-banner").is_none());
}

#[gpui::test]
fn the_control_socket_answers_a_request(cx: &mut TestAppContext) {
    // A real client connection: the line goes into the control channel on a
    // frame, and the inspect's answer is written back on the same socket.
    use std::io::{BufRead, BufReader, Write};
    let (shell, window) = open_shell(cx);
    let server = crate::engine::control_server::ControlServer::start(0).expect("a free port");
    let port = server.port();
    let token = server.token().to_owned();
    window.update(|_, cx| {
        shell.update(cx, |shell, _| shell.test_set_control_server(server));
    });
    let mut client = std::net::TcpStream::connect(("127.0.0.1", port)).expect("connects");
    client
        .write_all(
            format!(
                "{{\"id\":1,\"method\":\"ui.inspect\",\"params\":{{}},\"token\":\"{token}\"}}\n"
            )
            .as_bytes(),
        )
        .expect("written");
    client
        .set_read_timeout(Some(std::time::Duration::from_millis(200)))
        .ok();
    let mut reader = BufReader::new(client);
    let mut line = String::new();
    for _ in 0..50 {
        redraw(&shell, window);
        if reader.read_line(&mut line).is_ok() && !line.is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(line.contains("\"id\":1"), "the reply came back: {line:?}");
}

#[gpui::test]
fn the_window_title_follows_the_document(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    redraw(&shell, window);
    let (name, dirty) = window.update(|_, cx| {
        shell.read_with(cx, |shell, cx| {
            shell.engine_canvas().read(cx).with_session(|session| {
                session
                    .ds()
                    .map(|ds| (ds.doc.name.clone(), ds.is_dirty()))
                    .unwrap_or_default()
            })
        })
    });
    assert_eq!(
        window.window_title().unwrap_or_default(),
        format!("{name}{} – Spool", if dirty { " •" } else { "" }),
        "the title names the document, with its unsaved mark"
    );
    // An edit marks it unsaved.
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.test_run_engine_command(
                "node.create",
                serde_json::json!({
                    "type": "rectangle",
                    "x": 10.0,
                    "y": 10.0,
                    "width": 40.0,
                    "height": 30.0,
                }),
                cx,
            );
        });
    });
    redraw(&shell, window);
    let (name, dirty) = window.update(|_, cx| {
        shell.read_with(cx, |shell, cx| {
            shell.engine_canvas().read(cx).with_session(|session| {
                session
                    .ds()
                    .map(|ds| (ds.doc.name.clone(), ds.is_dirty()))
                    .unwrap_or_default()
            })
        })
    });
    assert_eq!(
        window.window_title().unwrap_or_default(),
        format!("{name}{} – Spool", if dirty { " •" } else { "" }),
        "the title follows the document after an edit too"
    );
}

#[gpui::test]
fn the_toolbar_actions_button_opens_the_palette(cx: &mut TestAppContext) {
    // The toolbar is its own entity with a plain host object, so the button and
    // the shell's palette share two cells.
    let (shell, window) = open_shell(cx);
    assert!(
        window.debug_bounds("palette-query").is_none(),
        "the palette starts closed"
    );
    let button = window
        .debug_bounds("toolbar-actions")
        .expect("the toolbar offers Actions");
    window.simulate_click(button.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        window.debug_bounds("palette-query").is_some(),
        "the button opened the palette"
    );
}

#[gpui::test]
fn closing_a_file_is_the_engines(cx: &mut TestAppContext) {
    // Closing a file is the engine's: the tab goes, the document is remembered
    // by its path, and file.reopenClosed brings it back while the window stays.
    use crate::engine::keymap::RunCommand;
    cx.update(|app| {
        app.bind_keys(crate::engine::keymap::bindings(
            figcraft_engine::keymap::Platform::current(),
        ));
    });
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/cascade");
    let (shell, window) =
        crate::engine::ui::test_window(cx, |_, cx| AppShell::new_with_project(Some(root), cx));
    redraw(&shell, window);
    // A second, pathless file, so closing the project's tab leaves the window.
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.test_run_engine_command(
                "file.newBoard",
                serde_json::json!({ "name": "Board" }),
                cx,
            );
        });
    });
    let docs = |shell: &Entity<AppShell>, window: &mut VisualTestContext| {
        window.update(|_, cx| {
            shell.read_with(cx, |shell, cx| {
                shell
                    .engine_canvas()
                    .read(cx)
                    .with_session(|session| session.docs.len())
            })
        })
    };
    let before = docs(&shell, window);
    assert!(before >= 2, "two files are open: {before}");
    let at = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out")
        .center();
    window.simulate_click(at, Modifiers::none());
    window.run_until_parked();
    window.dispatch_action(RunCommand::new(
        "file.close",
        serde_json::json!({ "index": 0, "force": true }),
    ));
    window.run_until_parked();
    redraw(&shell, window);
    assert_eq!(docs(&shell, window), before - 1, "one file closed");
}

#[gpui::test]
fn the_palettes_shortcut_opens_it(cx: &mut TestAppContext) {
    // Cmd+K is bound to the engine's app.actions, and GPUI runs bindings before
    // key handlers: the shell answers the action by opening the palette.
    use crate::engine::keymap::RunCommand;
    let (shell, window) = open_shell(cx);
    let at = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out")
        .center();
    window.simulate_click(at, Modifiers::none());
    window.run_until_parked();
    assert!(
        window.debug_bounds("palette-query").is_none(),
        "the palette starts closed"
    );
    window.dispatch_action(RunCommand::new("app.actions", serde_json::json!({})));
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        window.debug_bounds("palette-query").is_some(),
        "the shortcut opened the palette"
    );
}

#[gpui::test]
fn the_open_palette_takes_the_letters(cx: &mut TestAppContext) {
    // `r` is bound to the rectangle tool, but an open palette owns the keyboard.
    let (shell, window) = open_shell(cx);
    let at = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out")
        .center();
    window.simulate_click(at, Modifiers::none());
    window.run_until_parked();
    window.dispatch_action(crate::engine::keymap::RunCommand::new(
        "app.actions",
        serde_json::json!({}),
    ));
    window.run_until_parked();
    redraw(&shell, window);
    window.simulate_keystrokes("r");
    window.run_until_parked();
    let (tool, query) = window.update(|_, cx| {
        shell.read_with(cx, |shell, cx| {
            (
                shell.engine_canvas().read(cx).active_tool(),
                shell.test_palette_query().to_owned(),
            )
        })
    });
    assert_eq!(tool, "move", "the letter did not reach the tool");
    assert_eq!(query, "r", "it went to the palette's query instead");
}

/// Go Home from the tab bar and choose New design file, as a person does.
fn open_new_project_prompt(shell: &Entity<AppShell>, window: &mut VisualTestContext) {
    let home = window
        .debug_bounds("home-tab")
        .expect("the tab bar has Home");
    window.simulate_click(home.center(), Modifiers::none());
    window.run_until_parked();
    redraw(shell, window);
    let card = window
        .debug_bounds("home-new-project")
        .expect("Home offers New design file");
    window.simulate_click(card.center(), Modifiers::none());
    window.run_until_parked();
    redraw(shell, window);
}

#[gpui::test]
fn the_new_project_prompt_takes_the_letters(cx: &mut TestAppContext) {
    // `r` is bound to the rectangle tool, but the prompt is a text field.
    let (shell, window) = open_shell(cx);
    open_new_project_prompt(&shell, window);
    window.simulate_keystrokes("r");
    window.run_until_parked();
    let (tool, text) = window.update(|_, cx| {
        shell.read_with(cx, |shell, cx| {
            (
                shell.engine_canvas().read(cx).active_tool(),
                shell.test_new_project_text().map(str::to_owned),
            )
        })
    });
    assert_eq!(tool, "move", "the letter did not reach the tool");
    assert_eq!(text.as_deref(), Some("r"), "it went to the prompt");
}

/// A create that fails leaves the dialog open with the name and the reason.
/// It used to close and put the reason in a toast the home screen never
/// draws, so a failed New design file looked like nothing happening.
#[gpui::test]
fn a_failed_create_keeps_the_prompt_open_and_says_why(cx: &mut TestAppContext) {
    let folder = std::env::temp_dir();
    let name = format!("spool-taken-{}", std::process::id());
    let taken = folder.join(format!("{name}.spool"));
    std::fs::create_dir_all(&taken).expect("the folder is made");
    std::fs::write(taken.join("keep.txt"), "x").expect("the folder is not empty");
    let (shell, window) = open_shell(cx);
    open_new_project_prompt(&shell, window);
    window.update(|_, cx| {
        shell.update(cx, |shell, _| {
            shell.test_set_new_project_folder(folder.clone())
        })
    });
    window.simulate_input(&name);
    window.simulate_keystrokes("enter");
    redraw(&shell, window);
    let (text, error) = window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            (
                shell.test_new_project_text().map(str::to_owned),
                shell.test_new_project_error().map(str::to_owned),
            )
        })
    });
    let _ = std::fs::remove_dir_all(&taken);
    assert_eq!(
        text.as_deref(),
        Some(name.as_str()),
        "the dialog stays open with the name"
    );
    assert!(
        error
            .as_deref()
            .is_some_and(|error| error.contains("already")),
        "and says why it could not create it: {error:?}"
    );
}

#[gpui::test]
fn crop_mode_shows_the_bar_and_escape_leaves_it(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let layer = window
        .update(|_, cx| {
            shell.update(cx, |shell, cx| {
                let canvas = shell.engine_canvas().clone();
                canvas.update(cx, |canvas, cx| {
                    canvas.run_engine_command(
                        "node.create",
                        serde_json::json!({
                            "type": "rectangle",
                            "x": 40.0,
                            "y": 40.0,
                            "width": 80.0,
                            "height": 60.0,
                        }),
                        cx,
                    )
                })
            })
        })
        .and_then(|answer| answer["id"].as_u64())
        .map(figcraft_doc::NodeId)
        .expect("a layer");
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let canvas = shell.engine_canvas().clone();
            canvas.update(cx, |canvas, cx| canvas.begin_crop(layer, 0, cx));
        });
    });
    redraw(&shell, window);
    assert!(
        window.debug_bounds("crop-bar").is_some(),
        "the crop bar draws over the image"
    );
    let at = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out")
        .center();
    window.simulate_click(at, Modifiers::none());
    window.run_until_parked();
    window.simulate_keystrokes("escape");
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        window.debug_bounds("crop-bar").is_none(),
        "escape left crop mode"
    );
    // A preset shapes the rect at once: the bar holds its ratio.
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let canvas = shell.engine_canvas().clone();
            canvas.update(cx, |canvas, cx| canvas.begin_crop(layer, 0, cx));
        });
    });
    redraw(&shell, window);
    // The bar's preset button sits below the window, so the click cannot land:
    // the held ratio is set as the button would set it.
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let canvas = shell.engine_canvas().clone();
            canvas.update(cx, |canvas, _| canvas.test_hold_crop_ratio(1.0));
        });
    });
    redraw(&shell, window);
    let ratio = window.update(|_, cx| {
        shell.read_with(cx, |shell, cx| {
            shell.engine_canvas().read(cx).test_crop_ratio()
        })
    });
    let ratio = ratio.expect("a crop is still on");
    assert!(
        (ratio - 1.0).abs() < 1e-3,
        "the square preset squares the rect: {ratio}"
    );
}

#[gpui::test]
fn escape_closes_the_inspectors_popover(cx: &mut TestAppContext) {
    // Its dropdowns and popovers are rungs of the ladder, not things Escape
    // skips on its way to the selection.
    let (shell, window) = open_shell(cx);
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let canvas = shell.engine_canvas().clone();
            canvas.update(cx, |canvas, cx| {
                let answer = canvas.run_engine_command(
                    "node.create",
                    serde_json::json!({
                        "type": "frame",
                        "x": 40.0,
                        "y": 40.0,
                        "width": 320.0,
                        "height": 200.0,
                    }),
                    cx,
                );
                let id = answer.as_ref().and_then(|answer| answer["id"].as_u64());
                if let Some(id) = id {
                    canvas.run_engine_command("select.set", serde_json::json!({ "ids": [id] }), cx);
                }
                // The settings chip sits on the sizing row, which needs a layout.
                canvas.run_engine_command("layout.add", serde_json::json!({}), cx);
            });
        });
    });
    redraw(&shell, window);
    let settings = window
        .debug_bounds("inspector-layout-settings")
        .expect("the layout section offers its settings");
    window.simulate_click(settings.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        window.debug_bounds("popover-card").is_some(),
        "the settings popover draws"
    );
    let at = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out")
        .center();
    window.simulate_click(at, Modifiers::none());
    window.run_until_parked();
    window.simulate_keystrokes("escape");
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        window.debug_bounds("popover-card").is_none(),
        "escape closed it"
    );
}

#[gpui::test]
fn the_notices_list_copies_and_clears(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    window.update(|_, cx| {
        shell.update(cx, |shell, _| {
            shell.test_push_notice("Saved", 1_700_000_000);
        });
    });
    redraw(&shell, window);
    let bell = window
        .debug_bounds("alerts-button")
        .expect("the bell is in the top bar");
    window.simulate_click(bell.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        window.debug_bounds("alert-0").is_some(),
        "the message is listed"
    );
    assert!(
        window.debug_bounds("alert-unread-0").is_some(),
        "and marked unread while the list is open"
    );
    let copy = window
        .debug_bounds("alert-copy-0")
        .expect("the row offers Copy");
    window.simulate_click(copy.center(), Modifiers::none());
    window.run_until_parked();
    let text = window.update(|_, cx| {
        cx.read_from_clipboard().and_then(|item| {
            item.entries.into_iter().find_map(|entry| match entry {
                gpui::ClipboardEntry::String(string) => Some(string.text),
                _ => None,
            })
        })
    });
    assert_eq!(
        text.as_deref(),
        Some("Saved"),
        "the message is on the clipboard"
    );
    let clear = window
        .debug_bounds("alerts-clear")
        .expect("the list offers Clear all");
    window.simulate_click(clear.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        window.debug_bounds("alert-0").is_none(),
        "Clear all empties the log"
    );
}

#[gpui::test]
fn the_frame_times_are_measured(cx: &mut TestAppContext) {
    // The render's timer is recorded under the same kind as its count, so the
    // inspection's frameTimes is not always zero.
    crate::diagnostics::enable_for_tests();
    let (shell, window) = open_shell(cx);
    redraw(&shell, window);
    let answer = window
        .update(|_, cx| {
            shell.update(cx, |shell, cx| {
                shell.test_control(r#"{"id":1,"method":"ui.inspect","params":{}}"#, cx)
            })
        })
        .expect("answered");
    let times = &answer["result"]["frameTimes"];
    assert!(
        times["frames"].as_u64().unwrap_or(0) > 0,
        "the frame time is measured: {times}"
    );
    assert!(
        times["maxMs"].as_f64().unwrap_or(0.0) > 0.0,
        "and it is not zero: {times}"
    );
}

#[gpui::test]
fn the_inspection_reports_the_canvas_rect(cx: &mut TestAppContext) {
    // The canvas area and its uncovered share are part of ui.inspect, not
    // always-null fields.
    let (shell, window) = open_shell(cx);
    let answer = window
        .update(|_, cx| {
            shell.update(cx, |shell, cx| {
                shell.test_control(r#"{"id":1,"method":"ui.inspect","params":{}}"#, cx)
            })
        })
        .expect("answered");
    let canvas = &answer["result"]["canvas"];
    assert!(
        canvas["rect"].is_array(),
        "the canvas rect is reported: {canvas}"
    );
    assert!(
        canvas["uncovered"].is_number(),
        "and its uncovered share: {canvas}"
    );
}

#[gpui::test]
fn a_ui_set_resets_the_frame_stats(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    crate::diagnostics::enable_for_tests();
    crate::diagnostics::count("frames_drawn", 3);
    assert!(!crate::diagnostics::snapshot().is_empty());
    // The inspection carries the reference's three keys.
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let inspect = shell
                .test_control(r#"{"id":2,"method":"ui.inspect","params":{}}"#, cx)
                .expect("answered");
            let answer = &inspect["result"];
            for key in ["framesDrawn", "repaintCauses", "frameTimes"] {
                assert!(answer.get(key).is_some(), "{key} is in the inspection");
            }
            assert_eq!(
                answer["repaintCauses"][0]["at"],
                serde_json::json!("frames_drawn")
            );
        });
    });
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let answer = shell.test_control(
                r#"{"id":1,"method":"ui.set","params":{"resetFrameStats":true}}"#,
                cx,
            );
            assert!(answer.is_some(), "the request is answered");
        });
    });
    assert!(
        crate::diagnostics::snapshot().is_empty(),
        "the frame statistics are cleared"
    );
}

#[gpui::test]
fn a_queued_scroll_is_played(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let at = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out")
        .center();
    let view = |shell: &Entity<AppShell>, window: &mut VisualTestContext| {
        window.update(|_, cx| {
            shell.read_with(cx, |shell, cx| {
                let session = shell.engine_canvas().read(cx).session_handle();
                let view = session
                    .borrow()
                    .ds()
                    .map(|ds| (ds.view.cx, ds.view.cy))
                    .unwrap_or_default();
                view
            })
        })
    };
    let before = view(&shell, window);
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let line = format!(
                r#"{{"id":8,"method":"ui.input","params":{{"events":[{{"move":[{},{}]}},{{"scroll":[0,40]}}]}}}}"#,
                f32::from(at.x),
                f32::from(at.y)
            );
            assert!(shell.test_control(&line, cx).is_none());
        });
    });
    redraw(&shell, window);
    assert_ne!(
        before,
        view(&shell, window),
        "the injected scroll moved the view"
    );
}

#[gpui::test]
fn a_queued_text_is_typed(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    open_a_text_session(&shell, window, "Base");
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let line = r#"{"id":9,"method":"ui.input","params":{"events":[{"text":" more"}]}}"#;
            assert!(shell.test_control(line, cx).is_none());
        });
    });
    redraw(&shell, window);
    let text = engine_last_text(&shell, window).unwrap_or_default();
    assert!(
        text.contains(" more"),
        "the queued text was typed: {text:?}"
    );
}

#[gpui::test]
fn an_engine_panel_request_opens_the_inspectors_tab(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.test_run_engine_command("view.prototype", serde_json::json!({}), cx);
        });
    });
    let tab =
        window.update(|_, cx| shell.read_with(cx, |shell, cx| shell.inspector().read(cx).tab()));
    assert_eq!(tab, 1, "the prototype panel request opened its tab");
}

#[gpui::test]
fn the_shell_renders_and_lays_out_a_window(cx: &mut TestAppContext) {
    // The smallest possible proof that this facility works for Spool at all, and
    // the reason the tests below can be believed: if the real shell could not be
    // constructed and drawn here, every other test in this file would be
    // measuring nothing at all.
    let (shell, window) = open_shell(cx);
    assert!(
        window.debug_bounds("engine-canvas").is_some(),
        "the engine canvas must be laid out for a click to have anywhere to land"
    );
    assert!(
        !engine_nodes(&shell, window).is_empty(),
        "the engine document should be present"
    );
}

#[gpui::test]
fn clicking_a_canvas_object_gives_the_canvas_keyboard_focus(cx: &mut TestAppContext) {
    // This is the whole reason editor shortcuts were dead on the canvas. GPUI
    // dispatches a key event only to the nodes on the path from the focused node
    // up to the root. With nothing focused that path is the dispatch tree's
    // synthetic root alone, which carries none of the shell's listeners, so
    // Delete and Backspace were silently discarded — while the same keys worked
    // from Layers, because a Layers row focuses itself when clicked.
    let (shell, window) = open_shell(cx);

    assert!(
        !engine_canvas_holds_focus(&shell, window),
        "the canvas starts without keyboard focus"
    );

    create_engine_rectangle(&shell, window, 40.0, 40.0);
    click_engine_node(&shell, window, 1, Modifiers::none());

    assert!(
        engine_canvas_holds_focus(&shell, window),
        "a pointer interaction on the canvas must leave it holding keyboard focus"
    );
    assert_eq!(
        engine_selection(&shell, window).len(),
        1,
        "and the object under the pointer should be selected"
    );
}

/// The shared body of the two deletion tests below.
///
/// Both spellings get their own `#[gpui::test]` because they are two keystrokes
/// arriving at one command, and either could stop being routed on its own. They
/// share this body so the two cannot drift apart in what they check.
fn a_pressed_key_deletes_the_clicked_object(cx: &mut TestAppContext, key: &str) {
    // The full chain, driven by real events and nothing stubbed at the seams:
    //
    //   click -> the engine canvas takes focus -> the key is dispatched to the
    //   engine's keymap binding -> edit.delete -> the engine's session -> one
    //   history entry
    //
    // Every step of that is the engine's. The old version of this test drove
    // the retired runtime's own key handling, so it proved the retired runtime
    // worked, not the editor.
    let (shell, window) = open_shell(cx);
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    let before = engine_nodes(&shell, window).len();

    click_engine_node(&shell, window, 1, Modifiers::none());
    assert!(
        engine_selection(&shell, window).len() == 1,
        "{key}: the click should have selected something to delete"
    );

    // The history BEFORE the key press, so the assertion is about what the
    // deletion adds rather than about the total. Creating the rectangle is
    // itself a history entry, so the total is never one.
    let history_before = engine_undo_len(&shell, window);

    window.simulate_keystrokes(key);
    window.run_until_parked();

    assert_eq!(
        engine_nodes(&shell, window).len(),
        before - 1,
        "{key} must remove the selected object"
    );
    assert_eq!(
        engine_undo_len(&shell, window),
        history_before + 1,
        "{key} must record exactly one history entry"
    );
    assert_eq!(
        engine_selection(&shell, window).len(),
        0,
        "{key} must leave nothing selected"
    );
}

#[gpui::test]
fn delete_key_removes_the_clicked_object(cx: &mut TestAppContext) {
    a_pressed_key_deletes_the_clicked_object(cx, "delete");
}

#[gpui::test]
fn backspace_removes_the_clicked_object(cx: &mut TestAppContext) {
    a_pressed_key_deletes_the_clicked_object(cx, "backspace");
}

#[gpui::test]
fn deleting_several_selected_objects_is_one_history_entry(cx: &mut TestAppContext) {
    // Shift-click multi-selection, because a deletion that looped per object
    // would pass every single-object test above while writing N history entries.
    let (shell, window) = open_shell(cx);
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    create_engine_rectangle(&shell, window, 300.0, 40.0);
    let before = engine_nodes(&shell, window).len();
    let history_before = engine_undo_len(&shell, window);

    click_engine_node(&shell, window, 1, Modifiers::none());
    click_engine_node(&shell, window, 2, Modifiers::shift());
    assert_eq!(
        engine_selection(&shell, window).len(),
        2,
        "shift-click should add to the selection"
    );

    window.simulate_keystrokes("delete");
    window.run_until_parked();

    assert_eq!(
        engine_nodes(&shell, window).len(),
        before - 2,
        "both selected objects should be gone"
    );
    assert_eq!(
        engine_undo_len(&shell, window),
        history_before + 1,
        "two objects, one gesture, one history entry"
    );
}

#[gpui::test]
fn undo_and_redo_restore_and_reapply_a_keyboard_deletion(cx: &mut TestAppContext) {
    // Undo and redo are key-driven too, so they travel the same dispatch path and
    // are only as reachable as Delete was. Asserting Delete without these would
    // leave half the history contract unproven on the canvas.
    let (shell, window) = open_shell(cx);
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    let before = engine_nodes(&shell, window).len();
    // The engine's node id IS the identity: the engine's document was compiled
    // from the manifest, and the manifest's node id is the engine's NodeId.
    // So undo bringing back the same id is the same object coming back, not a
    // look-alike.
    let identity = engine_nodes(&shell, window)[1];

    click_engine_node(&shell, window, 1, Modifiers::none());
    window.simulate_keystrokes("delete");
    window.run_until_parked();
    assert_eq!(engine_nodes(&shell, window).len(), before - 1);

    window.simulate_keystrokes(UNDO);
    window.run_until_parked();
    assert_eq!(
        engine_nodes(&shell, window).len(),
        before,
        "undo must put the object back"
    );
    assert!(
        engine_nodes(&shell, window).contains(&identity),
        "and bring back the same node, not a new one"
    );

    window.simulate_keystrokes(REDO);
    window.run_until_parked();
    assert_eq!(
        engine_nodes(&shell, window).len(),
        before - 1,
        "redo must delete it again"
    );
}
// ── Gap B: the Text tool's handover into a text session ──────────────────────
//
// Everything here used to be untestable, because all of it happens in the
// pointer-up handler: the tool has to still be Text when that handler runs, so
// that it can tell a fresh Text object from anything else that happens to be
// selected, and the session it opens has to survive the tool changing
// immediately afterwards.

/// Every tool the toolbar renders, with the label a test can click by.
///
/// The selector strings are built once and deliberately leaked: `debug_bounds`
/// takes a `&'static str`, and a handful of short strings held for the life of
/// the test process is a smaller cost than threading a lifetime through every
/// helper that has to name a button.
fn toolbar_tools() -> &'static [(&'static str, crate::tools::Tool, &'static str)] {
    static TOOLS: OnceLock<Vec<(&'static str, crate::tools::Tool, &'static str)>> = OnceLock::new();
    TOOLS.get_or_init(|| {
        use crate::tools::Tool;
        // The ported toolbar's buttons shown before any group is opened.
        [
            ("Select", Tool::Select),
            ("Frame", Tool::Frame),
            ("Rectangle", Tool::Rectangle),
            ("Pen", Tool::Pen),
            ("Text", Tool::Text),
            ("Comment", Tool::Comment),
        ]
        .into_iter()
        .map(|(label, tool)| {
            let selector = format!("toolbar-tool-{}", crate::shell::engine_tool_name(tool));
            (
                label,
                tool,
                Box::leak(selector.into_boxed_str()) as &'static str,
            )
        })
        .collect()
    })
}

/// The `debug_bounds` selector for a tool button.
fn tool_selector(label: &str) -> &'static str {
    toolbar_tools()
        .iter()
        .find(|(candidate, _, _)| *candidate == label)
        .map(|(_, _, selector)| *selector)
        .unwrap_or_else(|| panic!("the toolbar should offer {label}"))
}

/// Put the canvas on a tool by clicking the real toolbar button.
///
/// Through the button rather than `set_tool`, so the test also proves the
/// toolbar is wired to the canvas at all.
fn choose_tool(window: &mut VisualTestContext, label: &str) {
    let button = window
        .debug_bounds(tool_selector(label))
        .unwrap_or_else(|| panic!("the toolbar should have a {label} button"));
    window.simulate_click(button.center(), Modifiers::none());
    window.run_until_parked();
}

/// Get the pending frame painted, so a freshly registered input handler is live.
///
/// Typing does not go through the mouse path. A mouse event makes GPUI redraw if
/// the window is dirty before dispatching it, which is why clicks work without
/// ceremony; a text input goes straight to whatever handler the last painted
/// frame offered. Opening a session registers the canvas's input handler during
/// paint, so that frame has to land before anything can be typed into it.
///
/// A mouse move is used because it is the cheapest event that forces the
/// redraw, and because it has no other effect worth asserting here.
fn flush_frame(window: &mut VisualTestContext, at: &gpui::Point<gpui::Pixels>) {
    window.simulate_mouse_move(*at, None, Modifiers::none());
    window.run_until_parked();
}

#[gpui::test]
fn a_text_tool_click_opens_a_session_and_hands_the_tool_back(cx: &mut TestAppContext) {
    // The handover, end to end. Both halves matter and they are adjacent: if the
    // tool changed before the pointer-up handler ran, the handler would not
    // recognise the object it had just made and no session would open; if the
    // tool changed by going through `set_tool`, that call commits an open text
    // edit and the session would close again the instant it opened.
    let (shell, window) = open_shell(cx);
    choose_tool(window, "Text");
    let before = engine_nodes(&shell, window).len();
    let undo_before = engine_undo_len(&shell, window);

    let spot = empty_engine_point(&shell, window);
    window.simulate_click(spot, Modifiers::none());
    window.run_until_parked();

    assert_eq!(
        engine_nodes(&shell, window).len(),
        before + 1,
        "a Text-tool click should create a text object"
    );
    assert_eq!(engine_selection(&shell, window).len(), 1, "and select it");
    assert!(
        engine_is_editing_text(&shell, window),
        "and open a session on it, so the caret can be typed into"
    );
    assert_eq!(
        read_engine_tool(&shell, window),
        "move",
        "the creation is over, so the tool goes back to Selection"
    );
    // NOT a history entry yet, and that is the engine's semantics rather than
    // a gap: a text object created by an open session is part of that session,
    // and the engine deletes it if the session is left empty. The creation is
    // committed -- as ONE entry -- when the session ends.
    assert_eq!(
        engine_undo_len(&shell, window),
        undo_before,
        "the text session is still open, so the creation is not committed yet"
    );
}

#[gpui::test]
fn typing_after_a_text_click_is_committed_when_the_session_ends(cx: &mut TestAppContext) {
    // Typing reaches the object, and ending the session is what commits it to
    // the history.
    let (shell, window) = open_shell(cx);
    choose_tool(window, "Text");

    let spot = empty_engine_point(&shell, window);
    window.simulate_click(spot, Modifiers::none());
    window.run_until_parked();
    flush_frame(window, &spot);

    let undo_before_typing = engine_undo_len(&shell, window);
    window.simulate_input("Hello");
    window.run_until_parked();
    assert!(
        engine_last_text(&shell, window).is_some(),
        "typing reaches the object the session opened"
    );

    // Click away from the text, which ends the session.
    //
    // Away, and not on the text itself: the text object was created at the
    // page's origin, which is where the view's centre is, so a click at the
    // origin would land on the text and move the caret rather than end
    // anything. The starter scene holds nothing else to click, so this is
    // empty page, well clear of the object.
    let away = engine_page_point(&shell, window, 150.0, 0.0);
    window.simulate_click(away, Modifiers::none());
    window.run_until_parked();

    assert!(
        !engine_is_editing_text(&shell, window),
        "clicking away should end the session"
    );
    assert_eq!(
        engine_undo_len(&shell, window),
        undo_before_typing + 1,
        "committing the session is its own history entry"
    );
}

/// Escape ends the text session, and what was typed stays.
///
/// The engine's real semantics, asserted through the real event path so that
/// the rung that answers Escape — the text rung, ahead of the tool rung — is
/// what is being tested.
///
/// The engine writes into the node as you type, so there is nothing for
/// Escape to discard: ending the session COMMITS it, as one history entry,
/// and the characters stay in the object. That is the engine's rule rather
/// than a gap in it, so the test says what the rule is instead of asserting a
/// discard that has no counterpart.
#[gpui::test]
fn escape_ends_the_text_session_and_keeps_what_was_typed(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    choose_tool(window, "Text");

    let spot = empty_engine_point(&shell, window);
    window.simulate_click(spot, Modifiers::none());
    window.run_until_parked();
    flush_frame(window, &spot);
    window.simulate_input("Hello");
    window.run_until_parked();
    assert_eq!(
        engine_last_text(&shell, window).as_deref(),
        Some("Hello"),
        "precondition: the text reached the object"
    );

    let undo_before = engine_undo_len(&shell, window);
    window.simulate_keystrokes("escape");
    window.run_until_parked();

    assert!(
        !engine_is_editing_text(&shell, window),
        "Escape should end the session"
    );
    assert_eq!(
        engine_last_text(&shell, window).as_deref(),
        Some("Hello"),
        "the engine writes into the node as you type, so ending the session keeps it"
    );
    assert_eq!(
        engine_undo_len(&shell, window),
        undo_before + 1,
        "ending the session commits it, as one history entry"
    );
}

// ── Gap C: one tool authority, and the toolbar that reports it ────────────────

/// Which tools the shell would show as active right now.
///
/// Reads the same expression the two toolbars render with, so this is the
/// toolbar's answer and not a re-derivation of it.
fn highlighted_tools(shell: &Entity<AppShell>, window: &mut VisualTestContext) -> Vec<String> {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            toolbar_tools()
                .iter()
                .filter(|(_, tool, _)| {
                    shell.test_engine_tool_is_highlighted(crate::shell::engine_tool_name(*tool), cx)
                })
                .map(|(label, _, _)| label.to_string())
                .collect()
        })
    })
}

#[gpui::test]
fn every_toolbar_button_selects_its_tool_and_highlights_only_itself(cx: &mut TestAppContext) {
    // Clicking the real buttons, for each tool the toolbar offers. The point is
    // not that the click works — it is that afterwards exactly one button claims
    // to be active, and it is the one the canvas is actually using. Two
    // independently mutable tool states cannot satisfy that.
    for (label, tool, _) in toolbar_tools().iter().copied() {
        let (shell, window) = open_shell(cx);
        choose_tool(window, label);

        assert_eq!(
            read_engine_tool(&shell, window),
            crate::shell::engine_tool_name(tool),
            "clicking {label} should put the engine canvas on that tool"
        );
        assert_eq!(
            highlighted_tools(&shell, window),
            vec![label.to_string()],
            "and {label} should be the only highlighted tool"
        );
    }
}

/// A keyboard shortcut reaches the engine, not the retired runtime.
///
/// The engine's keymap is figcraft's own table, and its tool shortcuts are the
/// same letters the toolbar shows. This asserts the whole path in one go: the
/// canvas takes focus, the key is dispatched through the engine's GPUI binding,
/// the binding becomes a `tool.*` command, and the command reaches the engine's
/// session -- which is the only thing that can change the engine's tool.
///
/// Asserting on the retired canvas here would prove nothing: the old runtime
/// has its own key handling and would have passed this test before the swap.
#[gpui::test]
fn a_tool_shortcut_reaches_the_engine(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    assert_eq!(
        read_engine_tool(&shell, window),
        "move",
        "the engine starts on its move tool"
    );

    // The canvas has to own the keyboard, or the key goes to the shell instead.
    let canvas_bounds = window
        .debug_bounds("engine-canvas")
        .expect("the engine canvas is on screen");
    window.simulate_click(canvas_bounds.center(), Modifiers::none());
    window.run_until_parked();

    window.simulate_keystrokes("f");
    window.run_until_parked();

    assert_eq!(
        read_engine_tool(&shell, window),
        "frame",
        "F is the engine's frame-tool shortcut, so the engine must be on it"
    );
    assert_eq!(
        highlighted_tools(&shell, window),
        vec!["Frame".to_string()],
        "and the toolbar must show that same tool, or the two have drifted"
    );
}

#[gpui::test]
fn the_toolbar_starts_on_selection(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    assert_eq!(
        read_engine_tool(&shell, window),
        "move",
        "the engine starts on its move tool, which is Spool's Select"
    );
    assert_eq!(
        highlighted_tools(&shell, window),
        vec!["Select".to_string()],
        "a fresh window should highlight Selection and nothing else"
    );
}

#[gpui::test]
fn a_successful_creation_returns_the_toolbar_to_selection(cx: &mut TestAppContext) {
    // Stale toolbar state is the failure this guards: the click ends a creation,
    // the canvas changes tool, and if the toolbar were reading anything else the
    // button would still be lit for a tool the user is no longer holding.
    for label in ["Frame", "Rectangle"] {
        let (shell, window) = open_shell(cx);
        choose_tool(window, label);

        let spot = empty_engine_point(&shell, window);
        window.simulate_click(spot, Modifiers::none());
        window.run_until_parked();

        assert_eq!(
            read_engine_tool(&shell, window),
            "move",
            "creating with {label} should end up on Selection"
        );
        assert_eq!(
            highlighted_tools(&shell, window),
            vec!["Select".to_string()],
            "so the {label} highlight should have gone with it"
        );
    }
}

#[gpui::test]
fn the_text_handover_leaves_the_toolbar_on_selection(cx: &mut TestAppContext) {
    // The Text case is separate because it changes tool by a different route:
    // the session opens first and the tool changes after, so the toolbar could
    // easily be left showing Text.
    let (shell, window) = open_shell(cx);
    choose_tool(window, "Text");

    let spot = empty_engine_point(&shell, window);
    window.simulate_click(spot, Modifiers::none());
    window.run_until_parked();

    assert!(
        engine_is_editing_text(&shell, window),
        "precondition: a session is open"
    );
    assert_eq!(
        highlighted_tools(&shell, window),
        vec!["Select".to_string()],
        "Text should not stay lit once its creation is over"
    );
}

#[gpui::test]
fn escape_walks_back_through_the_rungs_to_the_tool(cx: &mut TestAppContext) {
    // Escape answers the topmost thing with something to give up, in order. With
    // an object selected the selection rung answers first and the tool stays put;
    // a second Escape then reaches the tool. Asserting only the end state would
    // hide that ordering, which is the part worth protecting.
    //
    // Order matters here. The object is clicked first, while the Selection tool
    // is still in effect, because clicking with a creation tool in effect would
    // create rather than select. Choosing the tool afterwards is safe because a
    // toolbar button is not a focus target, so the canvas keeps the focus its
    // click gave it and the key still has somewhere to arrive.
    let (shell, window) = open_shell(cx);
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    click_engine_node(&shell, window, 1, Modifiers::none());
    choose_tool(window, "Rectangle");
    // Choosing a tool drops the selection (the engine's `tool.set`, as in the
    // reference), so the object is selected again with the tool held.
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.engine_canvas().update(cx, |canvas, cx| {
                canvas.run_engine_command("select.all", serde_json::json!({}), cx)
            });
        })
    });
    window.run_until_parked();

    assert!(
        engine_canvas_holds_focus(&shell, window),
        "picking a tool from the toolbar must not take focus away from the canvas"
    );
    assert_eq!(
        read_engine_tool(&shell, window),
        "rectangle",
        "choosing the tool should change it"
    );
    assert_eq!(
        engine_selection(&shell, window).len(),
        1,
        "and leave the selection from the click alone"
    );

    window.simulate_keystrokes("escape");
    window.run_until_parked();
    assert_eq!(
        engine_selection(&shell, window).len(),
        0,
        "the first Escape should give up the selection"
    );
    assert_eq!(
        read_engine_tool(&shell, window),
        "rectangle",
        "and stop there, because the tool rung is below the selection rung"
    );

    window.simulate_keystrokes("escape");
    window.run_until_parked();
    assert_eq!(
        read_engine_tool(&shell, window),
        "move",
        "the second Escape should give up the tool"
    );
    assert_eq!(
        highlighted_tools(&shell, window),
        vec!["Select".to_string()],
        "and the toolbar highlight should have followed"
    );
}

/// Escape closes a branch review before anything under it.
#[gpui::test]
fn escape_closes_the_branch_review(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    // The canvas takes the keyboard, as after any click on it.
    let canvas = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out");
    window.simulate_click(canvas.center(), Modifiers::none());
    window.run_until_parked();
    window.update(|_, cx| {
        shell.update(cx, |shell, _| shell.test_open_branch_review(0, "feature"));
    });
    redraw(&shell, window);
    assert!(
        window.update(|_, cx| shell.read_with(cx, |shell, _| shell.test_branch_review_open())),
        "the review is open"
    );
    window.simulate_keystrokes("escape");
    window.run_until_parked();
    assert!(
        !window.update(|_, cx| shell.read_with(cx, |shell, _| shell.test_branch_review_open())),
        "Escape closed the review"
    );
}

/// Preferences ▸ Scroll wheel zoom swaps what a mouse wheel and Cmd/Ctrl+wheel do.
#[gpui::test]
fn the_scroll_wheel_preference_swaps_zoom_and_scroll(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let at = window
        .debug_bounds("engine-canvas")
        .expect("the canvas is laid out")
        .center();
    let command = Modifiers {
        platform: true,
        ..Modifiers::none()
    };
    // Off (the default): a wheel scrolls, Cmd+wheel zooms.
    let (zoom0, ..) = engine_view(&shell, window);
    wheel(window, at, 3.0, Modifiers::none());
    let (zoom1, ..) = engine_view(&shell, window);
    assert_eq!(zoom1, zoom0, "a plain wheel does not zoom");
    wheel(window, at, 3.0, command);
    let (zoom2, ..) = engine_view(&shell, window);
    assert_ne!(zoom2, zoom1, "Cmd+wheel zooms");
    // On: a wheel zooms, Cmd+wheel scrolls.
    window.update(|_, cx| {
        shell.read_with(cx, |shell, cx| {
            let session = shell.engine_canvas().read(cx).session_handle();
            session
                .borrow_mut()
                .execute("pref.scrollWheelZoom", &serde_json::json!({"on": true}))
                .expect("the preference command");
        });
    });
    wheel(window, at, 3.0, Modifiers::none());
    let (zoom3, ..) = engine_view(&shell, window);
    assert_ne!(zoom3, zoom2, "with the preference on, the wheel zooms");
    wheel(window, at, 3.0, command);
    let (zoom4, ..) = engine_view(&shell, window);
    assert_eq!(zoom4, zoom3, "and Cmd+wheel no longer zooms");
}

/// A right-click selects the object under it.
#[gpui::test]
fn a_right_click_selects_the_object_under_it(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    create_engine_rectangle(&shell, window, 200.0, 40.0);
    let nodes = engine_nodes(&shell, window);
    let (first, second) = (nodes[1], nodes[2]);
    assert_eq!(
        engine_selection(&shell, window),
        vec![second],
        "the new one is selected"
    );
    let at = engine_node_centre(&shell, window, first);
    window.simulate_mouse_down(at, gpui::MouseButton::Right, Modifiers::none());
    window.simulate_mouse_up(at, gpui::MouseButton::Right, Modifiers::none());
    window.run_until_parked();
    assert_eq!(
        engine_selection(&shell, window),
        vec![first],
        "the right-click selected the one under it"
    );
}

/// The engine's id for the node with this name.
///
/// The name is the authored one, so a test says which object it means
/// instead of counting through the engine's node list.
fn engine_node_named(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
    name: &str,
) -> figcraft_doc::NodeId {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            let canvas = shell.engine_canvas().read(cx);
            canvas.with_session(|session| {
                let doc = session.doc().expect("the engine should have a document");
                doc.nodes()
                    .find(|node| node.name == name)
                    .map(|node| node.id)
                    .unwrap_or_else(|| panic!("the document should have a node named {name}"))
            })
        })
    })
}

// ── Persistence: the whole chain, from a keypress to the file on disk ──────────
//
// Everything above proves the interaction reaches the document. This proves the
// document reaches the source, because that is the part that is easy to believe
// and easy to get wrong: an editor can delete perfectly from the user's point of
// view and still write nothing, and then the object comes back on reopen.
//
// The chain under test, all of it through real events and real files:
//
//   open project -> click an object -> Delete -> Save -> reopen -> object gone

/// A scratch copy of the landing fixture, named like a project so `open` accepts
/// it, and removed on the way out so a failing test leaves nothing behind for
/// the next one to trip over.
fn scratch_project(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "spool-interaction-{name}-{}-{:?}.spool",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    copy_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/landing.spool"),
        &root,
    )
    .expect("the fixture project should copy");
    root
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// The identities of the nodes the engine is holding.
///
/// The engine's node id is the manifest's numeric id, so it is the one
/// identity that survives a save and a reopen.
fn identities(shell: &Entity<AppShell>, window: &mut VisualTestContext) -> Vec<u64> {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            let canvas = shell.engine_canvas().read(cx);
            canvas.with_session(|session| {
                let Ok(doc) = session.doc() else {
                    return Vec::new();
                };
                doc.nodes()
                    .filter(|node| !matches!(node.kind, figcraft_doc::NodeKind::Page { .. }))
                    .map(|node| node.id.0)
                    .collect()
            })
        })
    })
}

#[gpui::test]
#[ignore = "the engine's save path reports a node the manifest does not describe as unsupported -- \"not in lamine.yaml, so it has no source binding and nowhere to be authored\" -- so an object the editor created cannot be put in the source, and the create -> save -> delete -> save -> reopen chain this test is about cannot be run end to end. The fixture also compiles to zero-sized nodes under the engine (the authored CSS gives the frame no width or height), so there is nothing to click. Kept, NOT deleted: the coverage it provided is genuinely missing until the engine can author a created object."]
fn a_keyboard_deletion_survives_a_save_and_a_reopen(cx: &mut TestAppContext) {
    // The chain, all of it through real events and real files:
    //
    //   open project -> choose Rectangle -> click canvas to create -> Save ->
    //   click the new object -> Delete -> Save -> reopen
    //
    // Creation is in the chain on purpose. Deleting an object this session
    // created is the one deletion whose expected result is unambiguous, and it
    // exercises the remove path end to end: an object that exists in the source,
    // disappears from the source, and does not come back.
    let root = scratch_project("delete-round-trip");

    let (shell, window) = crate::engine::ui::test_window(cx, {
        let root = root.clone();
        move |_, cx| AppShell::new_with_project(Some(root), cx)
    });
    redraw(&shell, window);
    let original = identities(&shell, window);

    // Create with a click, which also selects the new object. No second click is
    // needed to select it, and deliberately none is made: objects overlap, so a
    // click aimed at a particular object can land on the frame around it, and
    // "the thing I just made is already selected" is both simpler and closer to
    // what a person would actually do.
    choose_tool(window, "Rectangle");
    let spot = empty_engine_point(&shell, window);
    window.simulate_click(spot, Modifiers::none());
    window.run_until_parked();

    let created = identities(&shell, window);
    let created_id = *created.last().expect("a created object");
    assert_eq!(
        created.len(),
        original.len() + 1,
        "the click should have created an object"
    );
    assert!(
        !original.contains(&created_id),
        "and it should be a new one, not one of the fixture's"
    );
    assert_eq!(
        engine_selection(&shell, window).len(),
        1,
        "the created object should be selected and ready for Delete"
    );

    // Put it in the source before deleting it, so the deletion has something real
    // to remove rather than undoing an unsaved creation.
    window.simulate_keystrokes("cmd-s");
    window.run_until_parked();

    window.simulate_keystrokes("delete");
    window.run_until_parked();
    assert!(
        !identities(&shell, window).contains(&created_id),
        "the object should be gone from the open document"
    );
    window.simulate_keystrokes("cmd-s");
    window.run_until_parked();

    let (reopened, second) = crate::engine::ui::test_window(cx, {
        let root = root.clone();
        move |_, cx| AppShell::new_with_project(Some(root), cx)
    });
    redraw(&reopened, second);
    let after_reopen = identities(&reopened, second);

    assert!(
        !after_reopen.contains(&created_id),
        "the deleted object must not come back from the source; reopened {after_reopen:?}"
    );
    assert_eq!(
        after_reopen.len(),
        original.len(),
        "and the objects that were never touched should all still be there"
    );

    let _ = std::fs::remove_dir_all(&root);
}

/// A window-coordinate point on the node with this identity.
///
/// Objects overlap — a frame covers the objects inside it — so "click index 0" is
/// not a reliable way to say which object a click means. Naming the identity is.
fn object_centre(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
    id: u64,
) -> gpui::Point<gpui::Pixels> {
    engine_node_centre(shell, window, figcraft_doc::NodeId(id))
}

#[gpui::test]
#[ignore = "the fixture compiles to zero-sized nodes under the engine -- the authored CSS gives the frame no width or height and the engine's compile does not invent a layout -- so the container has no box to click, and the shell's save reports its outcome through the status line rather than returning a result the test could hold. Kept, NOT deleted: the coverage it provided is genuinely missing until the engine lays a source-backed project out."]
fn deleting_a_container_takes_its_contents_with_it_and_still_saves(cx: &mut TestAppContext) {
    // Deleting a container deletes what is inside it.
    //
    // The rule is settled by the authored source rather than by taste: the
    // fixture nests two elements inside the container's `<main>`, so removing
    // that element removes them whether or not anyone says so. Leaving their
    // records behind would mean a `lamine.yaml` entry for an element no longer in
    // the source — a dangling binding, and the same class of corruption as the
    // dangling `parent` that used to make this save fail outright.
    //
    // Before the cascade this test was ignored and asserted the failure: nothing
    // was written, and because a failed save left the structure corrupt, every
    // later save failed the same way too.
    let root = scratch_project("container-delete");

    let (shell, window) = crate::engine::ui::test_window(cx, {
        let root = root.clone();
        move |_, cx| AppShell::new_with_project(Some(root), cx)
    });
    redraw(&shell, window);

    let all = identities(&shell, window);
    let container = all
        .first()
        .cloned()
        .expect("the fixture should have objects");
    // The landing fixture nests two objects inside the root frame, which is what
    // makes this the interesting case: they are children in lamine.yaml *and*
    // elements nested inside the container's element in the HTML.
    let (child_one, child_two) = (
        all.get(1).cloned().expect("a nested child"),
        all.get(2).cloned().expect("another nested child"),
    );
    let target = object_centre(&shell, window, container);
    window.simulate_click(target, Modifiers::none());
    window.run_until_parked();
    window.simulate_keystrokes("delete");
    window.run_until_parked();
    assert!(
        !identities(&shell, window).contains(&container),
        "precondition: the container is gone from the open document"
    );

    // The save is the point of the test. Before the cascade, this failed
    // validation with a dangling `parent`, wrote nothing, and every later save
    // failed the same way, so the user's deletion was silently lost.
    window.simulate_keystrokes("cmd-s");
    window.run_until_parked();
    let (message, failed) = window
        .update(|_, cx| shell.read_with(cx, |shell, _| shell.status_message()))
        .expect("the save reported something");
    assert!(
        !failed,
        "deleting a container must leave a project that can still be saved: {message}"
    );

    // And the cascade has to be real, not just saveable: the objects inside the
    // container went with it rather than being stranded.
    let after_delete = identities(&shell, window);
    assert!(
        !after_delete.contains(&container),
        "the container itself is gone"
    );
    for child in [&child_one, &child_two] {
        assert!(
            !after_delete.contains(child),
            "{child} was inside the deleted container and goes with it"
        );
    }

    // Reopening proves it reached the source rather than only the document.
    window.simulate_keystrokes("cmd-s");
    window.run_until_parked();
    let (reopened, second) = crate::engine::ui::test_window(cx, {
        let root = root.clone();
        move |_, cx| AppShell::new_with_project(Some(root), cx)
    });
    redraw(&reopened, second);
    // The assertion is that the deleted subtree does not come back, rather than
    // that the reopened project is empty. A project with no nodes cannot be
    // opened — there is nothing with a canvas representation — so the shell falls
    // back to the starter scene. That fallback is its own behaviour; what this
    // test is about is that none of the three deleted identities is in the source
    // any more.
    let after_reopen = identities(&reopened, second);
    for gone in [&container, &child_one, &child_two] {
        assert!(
            !after_reopen.contains(gone),
            "{gone} was deleted and must not reappear from the source; reopened \
             {after_reopen:?}"
        );
    }

    let _ = std::fs::remove_dir_all(&root);
}

#[gpui::test]
#[ignore = "the engine's save path reports a node the manifest does not describe as unsupported, so a text object the editor created cannot be put in the source and the typed text cannot survive a reopen. The fixture also compiles to zero-sized nodes, so the click that ends the session has nothing to land on. Kept, NOT deleted: the coverage it provided is genuinely missing until the engine can author a created object."]
fn text_typed_after_a_click_survives_a_save_and_a_reopen(cx: &mut TestAppContext) {
    // The same chain for the Text handover, because a text object has content the
    // shape tools do not, and content is the part a source-backed save is most
    // likely to lose.
    let root = scratch_project("text-round-trip");

    let (shell, window) = crate::engine::ui::test_window(cx, {
        let root = root.clone();
        move |_, cx| AppShell::new_with_project(Some(root), cx)
    });
    redraw(&shell, window);

    choose_tool(window, "Text");
    let spot = empty_engine_point(&shell, window);
    window.simulate_click(spot, Modifiers::none());
    window.run_until_parked();
    flush_frame(window, &spot);
    window.simulate_input("Typed");
    window.run_until_parked();

    // End the session so the typed text is committed before saving.
    click_engine_node(&shell, window, 0, Modifiers::none());
    window.run_until_parked();
    window.simulate_keystrokes("cmd-s");
    window.run_until_parked();

    let expected: Vec<String> = engine_texts(&shell, window);

    let (reopened, second) = crate::engine::ui::test_window(cx, {
        let root = root.clone();
        move |_, cx| AppShell::new_with_project(Some(root), cx)
    });
    redraw(&reopened, second);

    let after_reopen: Vec<String> = engine_texts(&reopened, second);
    assert!(
        after_reopen.iter().any(|text| text.contains("Typed")),
        "typed text should survive the round trip; reopened had {after_reopen:?}"
    );
    assert_eq!(
        after_reopen.len(),
        expected.len(),
        "and the object count should match what was saved"
    );

    let _ = std::fs::remove_dir_all(&root);
}

#[gpui::test]
#[ignore = "the engine's `object.rename` does not refuse a name another layer already holds -- it writes the name and leaves uniqueness to the metadata -- and the shell has no refusal channel any more: the retired runtime's canvas reported a refusal the shell could put in the status line, and the engine reports a refused command on stderr instead. Kept, NOT deleted: the coverage it provided is genuinely missing until there is somewhere for a refused rename to be shown."]
fn a_refused_rename_is_reported_in_the_status_line(cx: &mut TestAppContext) {
    // The whole chain through real events: create, rename with F2, create again,
    // try the same name. The second rename is refused because names are unique,
    // and it used to snap back to the old name with nothing on screen to say why.
    let root = scratch_project("refused-rename");
    let (shell, window) = crate::engine::ui::test_window(cx, {
        let root = root.clone();
        move |_, cx| AppShell::new_with_project(Some(root), cx)
    });
    redraw(&shell, window);

    let names = |shell: &Entity<AppShell>, window: &mut VisualTestContext| -> Vec<String> {
        window.update(|_, cx| {
            shell.read_with(cx, |shell, _| {
                let canvas = shell.engine_canvas().read(cx);
                canvas.with_session(|session| {
                    let Ok(doc) = session.doc() else {
                        return Vec::new();
                    };
                    doc.nodes()
                        .filter(|node| !matches!(node.kind, figcraft_doc::NodeKind::Page { .. }))
                        .map(|node| node.name.clone())
                        .collect()
                })
            })
        })
    };
    let create_and_rename = |shell: &Entity<AppShell>, window: &mut VisualTestContext| {
        choose_tool(window, "Rectangle");
        let spot = empty_engine_point(shell, window);
        window.simulate_click(spot, Modifiers::none());
        window.run_until_parked();
        window.simulate_keystrokes("f2 t a k e n enter");
        window.run_until_parked();
    };

    create_and_rename(&shell, window);
    assert!(
        names(&shell, window).contains(&"taken".to_owned()),
        "precondition: the first rename is accepted"
    );
    create_and_rename(&shell, window);

    let names = names(&shell, window);
    assert_eq!(
        names.iter().filter(|name| *name == "taken").count(),
        1,
        "the second rename is refused: {names:?}"
    );
    let (message, failed) = window
        .update(|_, cx| shell.read_with(cx, |shell, _| shell.status_message()))
        .expect("the refusal is on screen");
    assert!(failed, "shown as a failure");
    assert!(message.contains("taken"), "and says why: {message}");

    let _ = std::fs::remove_dir_all(&root);
}

// ── The keyboard: one character, one writer ─────────────────────────────────

/// A typed character lands once, and the whole word arrives.
///
/// The double-typing this covers was two writers for one character: the
/// canvas wrote it from the key event AND from the platform's text input,
/// which GPUI synthesises from the same keystroke, so every character landed
/// twice.
///
/// The exact string is asserted rather than a count, because the letters of
/// "Hello" are the ones the engine's own shortcuts are bound to — `H` flips
/// horizontally, `L` is the line tool, `O` is the ellipse tool — so a text
/// session that let a shortcut eat a character would type "He" and a count
/// alone would not say which.
#[gpui::test]
fn typing_into_a_text_object_types_each_character_once(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    choose_tool(window, "Text");

    let spot = empty_engine_point(&shell, window);
    window.simulate_click(spot, Modifiers::none());
    window.run_until_parked();
    flush_frame(window, &spot);
    assert!(
        engine_is_editing_text(&shell, window),
        "precondition: the click opened a text session"
    );

    window.simulate_input("Hello");
    window.run_until_parked();

    assert_eq!(
        engine_last_text(&shell, window).as_deref(),
        Some("Hello"),
        "each character must land exactly once, and in order"
    );
}

/// `⌘S` writes the open project back to its authored source.
///
/// The whole point of the chord is the file on disk, so the file is what is
/// asserted. The canvas holds the focus while it happens, because that is the
/// case that used to lose the save: the shell's key handler gave the keyboard
/// back to the engine, and the engine's `file.save` writes the engine's own
/// document format rather than the authored source Spool keeps.
#[gpui::test]
fn cmd_s_writes_the_engine_document_back_to_the_authored_source(cx: &mut TestAppContext) {
    let root = scratch_project("cmd-s-save");

    let (shell, window) = crate::engine::ui::test_window(cx, {
        let root = root.clone();
        move |_, cx| AppShell::new_with_project(Some(root), cx)
    });
    redraw(&shell, window);

    // The canvas takes the focus, the way a click on it does.
    let canvas_bounds = window
        .debug_bounds("engine-canvas")
        .expect("the engine canvas is on screen");
    window.simulate_click(canvas_bounds.center(), Modifiers::none());
    window.run_until_parked();
    assert!(
        engine_canvas_holds_focus(&shell, window),
        "the canvas must hold the focus: that is the case the save used to lose"
    );

    // Change the document through the engine, the way an edit does.
    let headline = engine_node_named(&shell, window, "Headline");
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.engine_canvas().update(cx, |canvas, cx| {
                canvas.run_engine_command(
                    "text.set",
                    serde_json::json!({"id": headline, "characters": "Shipped"}),
                    cx,
                );
            });
        });
    });
    window.run_until_parked();

    let page = root.join("pages/index.html");
    let before = std::fs::read_to_string(&page).expect("the authored page");
    assert!(
        before.contains("Design in source, structure in Spool"),
        "precondition: the authored text is still the fixture's"
    );

    window.simulate_keystrokes("cmd-s");
    window.run_until_parked();

    let after = std::fs::read_to_string(&page).expect("the authored page");
    assert_ne!(
        after, before,
        "the save must have written the authored file"
    );
    assert!(
        after.contains("Shipped"),
        "and it must be the editor's change that is on disk: {after}"
    );

    let _ = std::fs::remove_dir_all(&root);
}

// ── While a text session is open: who owns undo, redo and select-all ──────────
//
// The engine's own keymap is the authority on this. `edit.undo`, `edit.redo`,
// `select.all` and `edit.duplicate` are CANVAS chords, so they are not live
// while text is being edited: the text session is above the canvas, and the
// canvas answers those chords itself.
//
// The tests below drive the real chords through the real dispatch path and
// assert what the DOCUMENT says afterwards: the characters of the layer, the
// layers themselves, and the depth of the history.

/// The text session's own selection: the caret and its anchor, in characters.
///
/// The caret is where the next character would land and the anchor is where
/// the selection began, so a selection over the whole of "Hello" is `(5, 0)`.
fn engine_text_selection(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
) -> Option<(usize, usize)> {
    window.update(|_, cx| shell.read_with(cx, |shell, _| shell.engine_canvas().read(cx).caret()))
}

/// The engine's id for the last text node in the document.
fn engine_last_text_id(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
) -> figcraft_doc::NodeId {
    window.update(|_, cx| {
        shell.read_with(cx, |shell, _| {
            let canvas = shell.engine_canvas().read(cx);
            canvas.with_session(|session| {
                let doc = session.doc().expect("the engine should have a document");
                doc.nodes()
                    .filter_map(|node| node.kind.text().map(|_| node.id))
                    .last()
                    .expect("the document should have a text node")
            })
        })
    })
}

/// A text session with `text` typed into it, on a new text layer.
///
/// The Text tool's own path: the tool is chosen from the toolbar, a click on
/// the page creates the layer and opens the session, and the characters
/// arrive through the platform's text input.
fn open_a_text_session(shell: &Entity<AppShell>, window: &mut VisualTestContext, text: &str) {
    choose_tool(window, "Text");
    let spot = empty_engine_point(shell, window);
    window.simulate_click(spot, Modifiers::none());
    window.run_until_parked();
    flush_frame(window, &spot);
    assert!(
        engine_is_editing_text(shell, window),
        "precondition: the click opened a text session"
    );
    window.simulate_input(text);
    window.run_until_parked();
    assert_eq!(
        engine_last_text(shell, window).as_deref(),
        Some(text),
        "precondition: the text reached the layer"
    );
}

/// `⌘Z` while text is being edited undoes the TEXT, not the document.
///
/// A whole editing session is one undo step — figcraft's rule, and the rule
/// the corpus settled — so the undo removes the session's own edit: the
/// characters that were typed. The document's own earlier step is not
/// reached, which is what the rectangle in this test is for.
///
/// The assertions are about the DOCUMENT: the characters of the layer, the
/// layers themselves, and the depth of the history.
#[gpui::test]
fn cmd_z_while_editing_text_undoes_the_text_and_not_the_document(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    // A rectangle, so the document's own history has a step in it that the
    // text session's undo must not reach.
    let nodes_at_the_start = engine_nodes(&shell, window).len();
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    let nodes_before = engine_nodes(&shell, window).len();
    let history_before = engine_undo_len(&shell, window);

    open_a_text_session(&shell, window, "Hello");

    window.simulate_keystrokes(UNDO);
    window.run_until_parked();

    assert_eq!(
        engine_last_text(&shell, window).as_deref(),
        Some(""),
        "⌘Z must undo the characters that were typed"
    );
    assert_eq!(
        engine_nodes(&shell, window).len(),
        nodes_before + 1,
        "the layer the session created is still there: ⌘Z undid the text, not the layer"
    );
    assert_eq!(
        engine_undo_len(&shell, window),
        history_before,
        "and the document's own history is untouched: the session's one step was undone, not added"
    );
    assert!(
        !engine_is_editing_text(&shell, window),
        "the session is over: the step it was going to commit is the step that was undone"
    );
    // And the document's earlier step is still there to be undone itself: the
    // text session's undo did not spend it. Taking it back now that the
    // session is over puts the document where it was before the rectangle —
    // the engine's history is whole-document snapshots, not differences.
    window.simulate_keystrokes(UNDO);
    window.run_until_parked();
    assert_eq!(
        engine_nodes(&shell, window).len(),
        nodes_at_the_start,
        "the document's own history is still reachable now that the session is over"
    );
}

/// `⌘Z` puts the text back to what it was before the session.
///
/// The sharpest statement of the contract: the layer survives, the text it
/// held before the session survives, and only the characters typed during the
/// session are gone. An undo that reached past the session would have taken
/// the layer with it.
#[gpui::test]
fn cmd_z_while_editing_text_puts_the_text_back_to_what_it_was(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    open_a_text_session(&shell, window, "Hello");
    let nodes_before = engine_nodes(&shell, window).len();

    // End the session, so the text is committed and the layer is there.
    let away = engine_page_point(&shell, window, 150.0, 0.0);
    window.simulate_click(away, Modifiers::none());
    window.run_until_parked();
    assert!(
        !engine_is_editing_text(&shell, window),
        "precondition: the session ended"
    );
    assert_eq!(engine_last_text(&shell, window).as_deref(), Some("Hello"));

    // Back into it: the Text tool and a click on the text itself.
    choose_tool(window, "Text");
    let layer = engine_last_text_id(&shell, window);
    let on_the_text = engine_node_centre(&shell, window, layer);
    window.simulate_click(on_the_text, Modifiers::none());
    window.run_until_parked();
    flush_frame(window, &on_the_text);
    assert!(
        engine_is_editing_text(&shell, window),
        "precondition: the click opened a session on the text"
    );
    // The caret goes to the end of the text, so what is typed is appended.
    // The click's own index depends on the text layout, which is not what
    // this test is about.
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.engine_canvas().update(cx, |canvas, cx| {
                canvas.run_engine_command("text.edit.caret", serde_json::json!({ "index": 5 }), cx);
            });
        });
    });
    window.run_until_parked();
    window.simulate_input(" world");
    window.run_until_parked();
    assert_eq!(
        engine_last_text(&shell, window).as_deref(),
        Some("Hello world"),
        "precondition: the session added to the text"
    );

    window.simulate_keystrokes(UNDO);
    window.run_until_parked();

    assert_eq!(
        engine_last_text(&shell, window).as_deref(),
        Some("Hello"),
        "⌘Z must put the text back to what it was before this session"
    );
    assert_eq!(
        engine_nodes(&shell, window).len(),
        nodes_before,
        "and the layer must still be there: the undo is the text's, not the document's"
    );
}

/// `⌘A` while text is being edited selects the TEXT, not the layers.
///
/// The text session owns select-all, so the document's selection does not
/// change: the rectangle in this test is what `select.all` would have taken.
#[gpui::test]
fn cmd_a_while_editing_text_selects_the_text_and_not_the_layers(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    open_a_text_session(&shell, window, "Hello");

    window.simulate_keystrokes("cmd-a");
    window.run_until_parked();

    assert_eq!(
        engine_text_selection(&shell, window),
        Some((5, 0)),
        "⌘A must select the whole of the text"
    );
    assert_eq!(
        engine_selection(&shell, window).len(),
        1,
        "and it must not select the layers: the text session owns select-all"
    );
    assert_eq!(
        engine_last_text(&shell, window).as_deref(),
        Some("Hello"),
        "and it must not change the text"
    );
}

/// `⌘D` while text is being edited does nothing.
///
/// Duplicate is a canvas chord, so it is not live while a text session is
/// open, and a text buffer has nothing to duplicate. The assertions are about
/// the DOCUMENT: no new layer, no new history entry, and the text as it was.
#[gpui::test]
fn cmd_d_while_editing_text_does_nothing(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    open_a_text_session(&shell, window, "Hello");
    let nodes_before = engine_nodes(&shell, window).len();
    let history_before = engine_undo_len(&shell, window);

    window.simulate_keystrokes("cmd-d");
    window.run_until_parked();

    assert_eq!(
        engine_nodes(&shell, window).len(),
        nodes_before,
        "⌘D must not duplicate anything"
    );
    assert_eq!(
        engine_last_text(&shell, window).as_deref(),
        Some("Hello"),
        "and it must not touch the text"
    );
    assert_eq!(
        engine_undo_len(&shell, window),
        history_before,
        "and it must not record a history entry"
    );
    assert!(
        engine_is_editing_text(&shell, window),
        "the session is still open: ⌘D was not a text verb"
    );
}

/// `⌘⇧Z` while text is being edited does nothing.
///
/// Redo is a canvas chord, so it is not live while a text session is open —
/// and an open session has nothing to redo: it has not been committed yet, so
/// there is no text step to replay, and the document's redo stack is not the
/// session's to spend. The assertions are about the DOCUMENT: the text as it
/// was, the layers, and the depth of the history.
///
/// This is the one place Spool parts company with figcraft's own egui
/// frontend, which ends the session and runs `edit.redo` — a step that has
/// nothing to replay either, so the only thing it really does is commit the
/// session. Spool leaves the session open, because a chord that cannot do
/// anything should not change the state around it.
#[gpui::test]
fn cmd_shift_z_while_editing_text_does_nothing(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    create_engine_rectangle(&shell, window, 40.0, 40.0);
    open_a_text_session(&shell, window, "Hello");
    let nodes_before = engine_nodes(&shell, window).len();
    let history_before = engine_undo_len(&shell, window);

    window.simulate_keystrokes(REDO);
    window.run_until_parked();

    assert_eq!(
        engine_last_text(&shell, window).as_deref(),
        Some("Hello"),
        "⌘⇧Z must not touch the text"
    );
    assert_eq!(
        engine_nodes(&shell, window).len(),
        nodes_before,
        "and it must not add or remove a layer"
    );
    assert_eq!(
        engine_undo_len(&shell, window),
        history_before,
        "and it must not record a history entry"
    );
    assert!(
        engine_is_editing_text(&shell, window),
        "the session is still open: there was no text step to replay"
    );
}

#[gpui::test]
fn a_queued_file_shows_the_card_and_opens_after_two_frames(cx: &mut TestAppContext) {
    // The card is laid out invisibly on its first frame and shown on the second,
    // so a file opens on the third frame it waits, not the first.
    let (shell, window) = open_shell(cx);
    let before = engine_nodes(&shell, window).len();
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            shell.queue_open(crate::engine::pending_open::PendingOpen {
                label: "queued".to_owned(),
                params: serde_json::json!({"x": 0, "y": 0, "width": 20, "height": 20}),
                command: "shape.rectangle",
                target: None,
            });
            cx.notify();
        });
    });
    redraw(&shell, window);
    assert!(
        window.debug_bounds("pending-open-card").is_some(),
        "the card shows while the file waits"
    );
    redraw(&shell, window);
    assert!(
        window.debug_bounds("pending-open-card").is_none(),
        "then it opens and the card goes"
    );
    assert!(
        engine_nodes(&shell, window).len() > before,
        "the queued command ran on the session"
    );
}

#[gpui::test]
fn the_rail_variables_item_opens_the_variables_window_and_its_cross_closes_it(
    cx: &mut TestAppContext,
) {
    let (shell, window) = open_shell(cx);
    redraw(&shell, window);
    let item = window
        .debug_bounds("rail-Variables")
        .expect("the rail has Variables");
    window.simulate_click(item.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    redraw(&shell, window);
    assert!(
        window.debug_bounds("variables-dialog").is_some(),
        "Variables opens the window, as the reference's rail does"
    );
    let close = window
        .debug_bounds("variables-dialog-close")
        .expect("the window has its cross");
    window.simulate_click(close.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(
        window.debug_bounds("variables-dialog").is_none(),
        "the cross closes it"
    );
}

#[gpui::test]
fn a_template_card_makes_a_file_from_it_and_leaves_home(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let docs = |window: &mut VisualTestContext| {
        window.update(|_, cx| {
            shell.read_with(cx, |shell, cx| {
                shell
                    .engine_canvas()
                    .read(cx)
                    .with_session(|session| session.docs.len())
            })
        })
    };
    let before = docs(window);
    // As the app launches with no project: Home first, and nothing holds it open.
    window.update(|_, cx| shell.update(cx, |shell, _| shell.start_on_home()));
    redraw(&shell, window);
    let card = window
        .debug_bounds("home-template-card-mobile-app")
        .expect("the first run offers the Mobile app template");
    window.simulate_click(card.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(docs(window) > before, "the template became a new document");
    assert!(
        window.debug_bounds("home").is_none(),
        "the editor shows the new file, as the reference leaves Home"
    );
}

/// The Variables window is centred in the app's window. It was centred inside the Inspector
/// instead, which put most of it past the right edge.
#[gpui::test]
fn the_variables_window_opens_in_the_middle_of_the_app(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    window.update(|_, cx| {
        let inspector = shell.read(cx).inspector().clone();
        inspector.update(cx, |inspector, cx| inspector.open_variables_window(cx));
    });
    redraw_at(&shell, window, window_size());
    let dialog = window
        .debug_bounds("variables-dialog")
        .expect("the window is drawn");
    let off_centre = dialog.center().x - window_size().width / 2.0;
    assert!(
        off_centre.abs() < px(2.0),
        "it sits {off_centre:?} from the middle: {dialog:?}"
    );
    assert!(dialog.right() <= window_size().width);
}

// ── Unsaved work: what a save must not touch, and what a crash must not lose ───

/// Every file of a project, with its bytes.
fn project_files(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
    let mut files = std::collections::BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).expect("a folder").flatten() {
            if entry.file_name() == ".loki" {
                // Save points, which come and go without the design changing.
            } else if entry.path().is_dir() {
                folders.push(entry.path());
            } else {
                let bytes = std::fs::read(entry.path()).expect("a file");
                files.insert(entry.path(), bytes);
            }
        }
    }
    files
}

fn run(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
    id: &str,
    params: serde_json::Value,
) {
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| shell.run_engine_command(id, params, cx));
    });
    redraw(shell, window);
}

/// Save from the keyboard, with the canvas focused as it is while designing.
fn save(shell: &Entity<AppShell>, window: &mut VisualTestContext) {
    let spot = empty_engine_point(shell, window);
    window.simulate_click(spot, Modifiers::none());
    window.simulate_keystrokes("cmd-s");
    redraw(shell, window);
}

fn name_of(shell: &Entity<AppShell>, window: &mut VisualTestContext, id: u64) -> Option<String> {
    window.update(|_, cx| {
        let canvas = shell.read(cx).engine_canvas().read(cx);
        canvas.with_session(|session| {
            let node = session.doc().ok()?.node(figcraft_doc::NodeId(id))?;
            Some(node.name.clone())
        })
    })
}

/// Save compares a document with the project's files and removes what the document
/// lacks. With another tab in front it used to be handed that tab's document, which
/// lacks all of it.
#[gpui::test]
fn saving_with_another_tab_in_front_leaves_the_project_alone(cx: &mut TestAppContext) {
    let root = scratch_project("other-tab");
    let before = project_files(&root);
    let project = root.clone();
    let (shell, window) = crate::engine::ui::test_window(cx, move |_, cx| {
        AppShell::new_with_project(Some(project), cx)
    });
    redraw(&shell, window);
    run(&shell, window, "file.new", serde_json::json!({}));
    save(&shell, window);
    assert_eq!(project_files(&root), before);
    // It is saved as a file of its own instead, and there from then on.
    assert!(window.did_prompt_for_new_path(), "it asks where");
    let own = root.with_extension("figcraft");
    window.simulate_new_path_selection(|_| Some(own.clone()));
    redraw(&shell, window);
    assert!(own.exists());
    draw_rectangle(&shell, window, "Badge");
    let first = std::fs::read(&own).expect("the file");
    save(&shell, window);
    assert!(!window.did_prompt_for_new_path(), "once");
    assert_ne!(std::fs::read(&own).expect("the file"), first);
    assert_eq!(project_files(&root), before);
    let _ = std::fs::remove_file(&own);
    let _ = std::fs::remove_dir_all(&root);
}

/// The whole chain: an edit nobody saved, the run ending, the next one offering it
/// back, and the restored document still saving into the project it came from.
#[gpui::test]
fn unsaved_project_work_is_offered_back_and_still_saves_to_the_project(cx: &mut TestAppContext) {
    let root = scratch_project("recovered");
    let before = project_files(&root);
    let copies = root.with_extension("recovery");
    let _ = std::fs::remove_dir_all(&copies);
    let start = || {
        let (project, copies) = (root.clone(), copies.clone());
        move |_: &mut gpui::Window, cx: &mut gpui::Context<AppShell>| {
            let mut shell = AppShell::new_with_project(Some(project), cx);
            shell.start_recovery(&copies, cx);
            shell
        }
    };
    let (shell, window) = crate::engine::ui::test_window(cx, start());
    redraw(&shell, window);
    let id = identities(&shell, window)[0];
    run(
        &shell,
        window,
        "node.set",
        serde_json::json!({"id": id, "props": {"name": "Unsaved name"}}),
    );
    assert_eq!(name_of(&shell, window, id).as_deref(), Some("Unsaved name"));
    // The clock writes the copy: nothing is asked to save on the way out of a crash.
    window.executor().advance_clock(crate::recovery::EVERY);
    window.run_until_parked();
    let written = std::fs::read_dir(&copies)
        .expect("the copies")
        .flatten()
        .filter(|entry| entry.path().is_dir())
        .flat_map(|entry| std::fs::read_dir(entry.path()).expect("a run").flatten())
        .any(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext == "figcraft")
        });
    assert!(written, "a copy was written while the editor ran");
    assert_eq!(project_files(&root), before, "the project was not");
    window.update(|window, _| window.remove_window());
    drop(shell);
    window.run_until_parked();

    let (shell, window) = crate::engine::ui::test_window(cx, start());
    redraw(&shell, window);
    assert_ne!(name_of(&shell, window, id).as_deref(), Some("Unsaved name"));
    let offered = window.update(|_, cx| shell.read(cx).test_offered());
    assert_eq!(offered.len(), 1);
    assert!(
        window.debug_bounds("recovery-restore-0").is_some(),
        "the offer is on screen"
    );
    window.update(|_, cx| shell.update(cx, |shell, cx| shell.test_restore_first(cx)));
    redraw(&shell, window);
    assert_eq!(name_of(&shell, window, id).as_deref(), Some("Unsaved name"));
    let offered = window.update(|_, cx| shell.read(cx).test_offered());
    assert!(offered.is_empty(), "a restored copy is not offered again");

    save(&shell, window);
    let after = project_files(&root);
    let manifest = String::from_utf8_lossy(&after[&root.join("lamine.yaml")]).into_owned();
    assert!(manifest.contains("Unsaved name"), "{manifest}");
    window.executor().advance_clock(crate::recovery::EVERY);
    window.run_until_parked();
    window.update(|window, _| window.remove_window());
    drop(shell);
    window.run_until_parked();
    let (shell, window) = crate::engine::ui::test_window(cx, start());
    redraw(&shell, window);
    let offered = window.update(|_, cx| shell.read(cx).test_offered());
    assert!(offered.is_empty(), "saved work is not offered back");
    let _ = std::fs::remove_dir_all(&copies);
    let _ = std::fs::remove_dir_all(&root);
}

// ── Loki in the app: nobody saves, and nothing is lost ────────────────────────

fn tend(shell: &Entity<AppShell>, window: &mut VisualTestContext) {
    window.update(|_, cx| shell.update(cx, |shell, cx| shell.test_tend(cx)));
    redraw(shell, window);
}

/// The front document's branches (name, state, layers) and its versions' names, oldest first.
fn history(
    shell: &Entity<AppShell>,
    window: &mut VisualTestContext,
) -> (Vec<(String, String, usize)>, Vec<String>) {
    window.update(|_, cx| {
        let canvas = shell.read(cx).engine_canvas().read(cx);
        canvas.with_session(|session| {
            let main = &session.docs[0];
            let live = figcraft_engine::branches::current(session, main.uid);
            let branches = live.iter().map(|b| {
                let layers = b.head.nodes().count();
                (b.name.clone(), format!("{:?}", b.state), layers)
            });
            let versions = main.versions.iter().map(|v| v.name.clone());
            (branches.collect(), versions.collect())
        })
    })
}

fn open_project_shell<'a>(
    root: &Path,
    cx: &'a mut TestAppContext,
) -> (Entity<AppShell>, &'a mut VisualTestContext) {
    let project = root.to_path_buf();
    let (shell, window) = crate::engine::ui::test_window(cx, move |_, cx| {
        AppShell::new_with_project(Some(project), cx)
    });
    redraw(&shell, window);
    (shell, window)
}

fn draw_rectangle(shell: &Entity<AppShell>, window: &mut VisualTestContext, name: &str) {
    let layer = serde_json::json!({
        "type": "rectangle", "name": name, "x": 10, "y": 10, "width": 40, "height": 30,
    });
    run(shell, window, "node.create", layer);
}

#[gpui::test]
fn work_is_saved_and_named_by_itself(cx: &mut TestAppContext) {
    let root = scratch_project("loki-auto");
    let (shell, window) = open_project_shell(&root, cx);
    let before = project_files(&root);
    tend(&shell, window);
    assert_eq!(project_files(&root), before);
    assert!(
        !root.join(".loki").exists(),
        "looking at a project changes nothing"
    );
    draw_rectangle(&shell, window, "Badge");
    tend(&shell, window);
    let html = std::fs::read_to_string(root.join("pages/index.html")).expect("the page");
    assert!(
        html.contains("spool-node-1\""),
        "the layer is in the source: {html}"
    );
    assert_eq!(history(&shell, window).1, ["Start", "Added Badge"]);
    let title = window.window_title().unwrap_or_default();
    assert!(!title.contains('•'), "nothing is left to save: {title}");
    let saved = project_files(&root);
    tend(&shell, window);
    assert_eq!(history(&shell, window).1.len(), 2, "once");
    assert_eq!(project_files(&root), saved);
    let _ = std::fs::remove_dir_all(&root);
}

/// A branch used to live only as long as the window.
#[gpui::test]
fn a_branch_is_there_after_a_restart_and_the_project_is_untouched(cx: &mut TestAppContext) {
    let root = scratch_project("loki-restart");
    let before = project_files(&root);
    let (shell, window) = open_project_shell(&root, cx);
    run(
        &shell,
        window,
        "branch.create",
        serde_json::json!({"name": "Bolder"}),
    );
    draw_rectangle(&shell, window, "Badge");
    tend(&shell, window);
    assert_eq!(
        project_files(&root),
        before,
        "a branch is not in the project's files"
    );
    let made = history(&shell, window).0;
    window.update(|window, _| window.remove_window());
    drop(shell);

    let (shell, window) = open_project_shell(&root, cx);
    let (branches, _) = history(&shell, window);
    assert_eq!(branches, made);
    assert_eq!((&*branches[0].0, &*branches[0].1), ("Bolder", "Active"));
    // Pruned, and back.
    let id = window.update(|_, cx| {
        let canvas = shell.read(cx).engine_canvas().read(cx);
        canvas.with_session(|session| session.docs[0].branches[0].id.clone())
    });
    run(
        &shell,
        window,
        "branch.archive",
        serde_json::json!({ "id": id }),
    );
    tend(&shell, window);
    assert_eq!(history(&shell, window).0[0].1, "Archived");
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let canvas = shell.engine_canvas().clone();
            canvas.update(cx, |canvas, cx| {
                let id = serde_json::json!({ "id": id });
                canvas.with_session_mut(cx, |session| session.request_ui("branch.regrow", id));
            });
            // Any command has the shell answer what is waiting.
            shell.run_engine_command("select.none", serde_json::json!({}), cx);
        });
    });
    redraw(&shell, window);
    assert_eq!(history(&shell, window).0[0].1, "Active");
    // And merged: the project gets the layer, the branch is put away.
    run(
        &shell,
        window,
        "branch.merge",
        serde_json::json!({ "id": id }),
    );
    tend(&shell, window);
    let html = std::fs::read_to_string(root.join("pages/index.html")).expect("the page");
    assert_ne!(project_files(&root), before);
    assert_eq!(history(&shell, window).0[0].1, "Merged");
    window.update(|window, _| window.remove_window());
    drop(shell);
    let (shell, window) = open_project_shell(&root, cx);
    assert_eq!(history(&shell, window).0[0].1, "Merged", "{html}");
    let _ = std::fs::remove_dir_all(&root);
}

/// What an agent does in its folder appears as a branch, and comparing it draws both designs.
#[gpui::test]
fn an_agents_work_appears_and_is_compared_as_pictures(cx: &mut TestAppContext) {
    let root = scratch_project("loki-agent");
    let (shell, window) = open_project_shell(&root, cx);
    let loki = spool_loki::Loki::open(&root).expect("the project");
    let work = loki
        .start(None, "Warmer headline", Some("claude"))
        .expect("a folder");
    let page = work.folder.join("pages/index.html");
    let html = std::fs::read_to_string(&page).expect("the page");
    std::fs::write(&page, html.replace("</h1>", " today</h1>")).expect("the agent's edit");
    loki.collect(std::time::Duration::ZERO).expect("collected");
    tend(&shell, window);
    let (branches, _) = history(&shell, window);
    assert_eq!(branches[0].0, "Warmer headline");
    let (id, by) = window.update(|_, cx| {
        let canvas = shell.read(cx).engine_canvas().read(cx);
        canvas.with_session(|session| {
            let branch = &session.docs[0].branches[0];
            let version = branch.versions.last().expect("a save point");
            (branch.id.clone(), version.description.clone())
        })
    });
    assert_eq!(by, "By claude");
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let canvas = shell.engine_canvas().clone();
            canvas.update(cx, |canvas, cx| {
                let sides = serde_json::json!({ "from": id, "to": null });
                canvas.with_session_mut(cx, |s| s.request_ui("view.versionCompare", sides));
            });
            shell.run_engine_command("select.none", serde_json::json!({}), cx);
        });
    });
    redraw(&shell, window);
    for side in ["version-compare-image-from", "version-compare-image-to"] {
        let bounds = window
            .debug_bounds(side)
            .unwrap_or_else(|| panic!("no {side}"));
        assert!(
            bounds.size.width > px(100.0),
            "{side} is a picture: {bounds:?}"
        );
    }
    window.update(|_, cx| {
        shell.update(cx, |shell, cx| {
            let canvas = shell.engine_canvas().clone();
            canvas.update(cx, |canvas, cx| {
                let id = serde_json::json!({ "id": id });
                canvas.with_session_mut(cx, |s| s.request_ui("branch.review", id));
            });
            shell.run_engine_command("select.none", serde_json::json!({}), cx);
            assert!(shell.test_branch_review_open());
        });
    });
    let _ = std::fs::remove_dir_all(&root);
}

/// `spool-cli loki switch` under an open project: the unsaved work goes to the branch it was made
/// on, and the window follows.
#[gpui::test]
fn the_window_follows_a_switch_made_elsewhere(cx: &mut TestAppContext) {
    let root = scratch_project("loki-switch");
    let (shell, window) = open_project_shell(&root, cx);
    draw_rectangle(&shell, window, "Saved");
    tend(&shell, window);
    let loki = spool_loki::Loki::open(&root).expect("the project");
    loki.branch("loud", None).expect("a branch");
    draw_rectangle(&shell, window, "Not saved");
    loki.switch("loud").expect("switched");
    let there = project_files(&root);
    tend(&shell, window);
    assert_eq!(
        project_files(&root),
        there,
        "the other branch is not overwritten"
    );
    let (branches, _) = history(&shell, window);
    let (name, _, layers) = &branches[0];
    assert_eq!(
        (&**name, *layers),
        ("trunk", 6),
        "a page, the fixture's three, and both"
    );
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui::test]
fn the_branch_button_opens_the_branches_with_nothing_selected(cx: &mut TestAppContext) {
    let root = scratch_project("loki-button");
    let (shell, window) = open_project_shell(&root, cx);
    assert!(window.debug_bounds("version-current").is_none());
    let button = window
        .debug_bounds("branch-menu-button")
        .expect("the branch button");
    window.simulate_click(button.center(), Modifiers::none());
    redraw(&shell, window);
    redraw(&shell, window);
    assert!(window.debug_bounds("version-current").is_some());
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui::test]
fn about_opens_from_the_help_menu_and_closes(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    let help = window.debug_bounds("help-button").expect("the help button");
    window.simulate_click(help.center(), Modifiers::none());
    redraw(&shell, window);
    let about = window.debug_bounds("shell-menu-4").expect("About");
    window.simulate_click(about.center(), Modifiers::none());
    redraw(&shell, window);
    let close = window.debug_bounds("credits-close").expect("the window");
    window.simulate_click(close.center(), Modifiers::none());
    redraw(&shell, window);
    assert!(window.debug_bounds("credits-close").is_none());
}

fn close_front_tab(shell: &Entity<AppShell>, window: &mut VisualTestContext) {
    let uid = window.update(|_, cx| {
        let canvas = shell.read(cx).engine_canvas().read(cx);
        canvas.with_session(|session| session.ds().expect("a tab").uid)
    });
    let close: &'static str = Box::leak(format!("tab-close-{uid}").into_boxed_str());
    let close = window.debug_bounds(close).expect("the tab has an X");
    window.simulate_click(close.center(), Modifiers::none());
    redraw(shell, window);
}

fn open_tabs(shell: &Entity<AppShell>, window: &mut VisualTestContext) -> usize {
    window.update(|_, cx| {
        let canvas = shell.read(cx).engine_canvas().read(cx);
        canvas.with_session(|session| session.docs.len())
    })
}

/// The X used to close a tab only while the tab was being dragged, which it never is.
#[gpui::test]
fn the_x_closes_a_tab_and_the_last_one_leaves_home(cx: &mut TestAppContext) {
    let root = scratch_project("close-x");
    let (shell, window) = open_project_shell(&root, cx);
    run(&shell, window, "file.new", serde_json::json!({}));
    assert_eq!(open_tabs(&shell, window), 2);
    close_front_tab(&shell, window);
    assert_eq!(
        open_tabs(&shell, window),
        1,
        "an untouched file just closes"
    );
    // The project's work is saved on the way out, without a question.
    draw_rectangle(&shell, window, "Badge");
    close_front_tab(&shell, window);
    assert!(!window.has_pending_prompt());
    assert_eq!(open_tabs(&shell, window), 0);
    let html = std::fs::read_to_string(root.join("pages/index.html")).expect("the page");
    assert!(html.contains("spool-node-1\""), "{html}");
    assert!(
        window.debug_bounds("home-sidebar").is_some(),
        "Home is shown"
    );
    // And Home still works.
    run(&shell, window, "file.new", serde_json::json!({}));
    assert_eq!(open_tabs(&shell, window), 1);
    let _ = std::fs::remove_dir_all(&root);
}

#[gpui::test]
fn closing_an_unsaved_file_asks_first(cx: &mut TestAppContext) {
    let (shell, window) = open_shell(cx);
    draw_rectangle(&shell, window, "Badge");
    close_front_tab(&shell, window);
    assert_eq!(open_tabs(&shell, window), 1);
    window.simulate_prompt_answer("Cancel");
    redraw(&shell, window);
    assert_eq!(open_tabs(&shell, window), 1, "Cancel keeps it");
    close_front_tab(&shell, window);
    window.simulate_prompt_answer("Don't save");
    redraw(&shell, window);
    assert_eq!(open_tabs(&shell, window), 0);
}

/// The AI chats open beside the canvas, which gives up exactly the room they take.
#[gpui::test]
fn the_chat_button_opens_the_chats_beside_the_canvas(cx: &mut TestAppContext) {
    let (shell, window) =
        crate::engine::ui::test_window(cx, |_, cx| AppShell::new_with_project(None, cx));
    redraw(&shell, window);
    let click = |window: &mut VisualTestContext, selector: &'static str| {
        let target = window.debug_bounds(selector).expect(selector).center();
        window.simulate_click(target, Modifiers::none());
        window.run_until_parked();
        redraw(&shell, window);
    };
    let before = window.debug_bounds("engine-canvas").expect("the canvas");
    assert!(window.debug_bounds("chat-panel").is_none());

    click(window, "chat-button");
    let canvas = window.debug_bounds("engine-canvas").expect("the canvas");
    let panel = window.debug_bounds("chat-panel").expect("the chats");
    assert_eq!(canvas.size.width + panel.size.width, before.size.width);
    assert!(canvas.right() <= panel.left(), "the chats cover the canvas");
    // A chat that cannot open says so in its place.
    assert!(window.debug_bounds("chat-error").is_some());

    click(window, "chat-1");
    assert!(window.debug_bounds("chat-panel").is_some());
    click(window, "chat-button");
    assert!(window.debug_bounds("chat-panel").is_none());
    let after = window.debug_bounds("engine-canvas").expect("the canvas");
    assert_eq!(after.size.width, before.size.width);
}

/// Type `request` into the chat box and press Enter.
fn ask(shell: &Entity<AppShell>, window: &mut VisualTestContext, request: &str) {
    let field = window.debug_bounds("ask-field").expect("the chat box");
    flush_frame(window, &field.center());
    window.simulate_click(field.center(), Modifiers::none());
    redraw(shell, window);
    window.simulate_input(request);
    redraw(shell, window);
    window.simulate_keystrokes("enter");
    window.run_until_parked();
    redraw(shell, window);
}

/// Without an agent there is nobody to ask, and the box says so.
#[gpui::test]
fn the_chat_box_says_when_it_cannot_ask(cx: &mut TestAppContext) {
    let (shell, window) =
        crate::engine::ui::test_window(cx, |_, cx| AppShell::new_with_project(None, cx));
    redraw(&shell, window);
    assert!(window.debug_bounds("ask-trouble").is_none());
    // Its letters are tool shortcuts everywhere else.
    let tool = read_engine_tool(&shell, window);
    ask(&shell, window, "crop the vector frame");
    assert_eq!(read_engine_tool(&shell, window), tool);
    assert!(window.debug_bounds("ask-trouble").is_some());
}

/// What an agent does is offered as a branch, and the open project stays as it was.
#[cfg(unix)]
#[gpui::test]
fn asking_for_a_change_makes_a_branch_to_look_at(cx: &mut TestAppContext) {
    let root = scratch_project("ask");
    let tools = root.with_extension("tools");
    std::fs::create_dir_all(&tools).expect("a folder");
    let script = r##"cat > /dev/null
sed -i.old 's/Start designing/Come on in/' pages/index.html && rm pages/index.html.old
echo '{"type":"item.completed","item":{"type":"agent_message","text":"Let me look."}}'
echo '{"type":"item.completed","item":{"type":"file_change"}}'
echo '{"type":"item.completed","item":{"type":"agent_message","text":"Friendlier."}}'"##;
    let agent = crate::agents::tests::stand_in(&tools, script);
    let (shell, window) = open_project_shell(&root, cx);
    let before = std::fs::read(root.join("pages/index.html")).expect("the page");
    window.update(|_, cx| shell.update(cx, |shell, _| shell.test_agent(agent)));

    ask(&shell, window, "Friendlier button");
    window.update(|_, cx| shell.update(cx, |shell, cx| shell.test_hear(cx)));
    redraw(&shell, window);

    assert!(window.debug_bounds("ask-trouble").is_none(), "it worked");
    let see = window
        .debug_bounds("ask-see-1")
        .expect("the change is offered");
    let (branches, _) = history(&shell, window);
    assert_eq!(branches.len(), 1);
    assert_eq!(branches[0].0, "Friendlier button");
    let after = std::fs::read(root.join("pages/index.html")).expect("the page");
    assert_eq!(after, before, "the open project was not touched");

    flush_frame(window, &see.center());
    window.simulate_click(see.center(), Modifiers::none());
    window.run_until_parked();
    redraw(&shell, window);
    assert!(window.debug_bounds("branch-review-window").is_some());
    let _ = std::fs::remove_dir_all(&tools);
    let _ = std::fs::remove_dir_all(&root);
}

/// A new design has no page and no files. Asking for one makes it a project, and with nothing to
/// compare the result with, it goes straight onto the canvas.
#[cfg(unix)]
#[gpui::test]
fn asking_in_a_new_design_makes_it_a_project_and_fills_the_canvas(cx: &mut TestAppContext) {
    let tools = std::env::temp_dir().join(format!("spool-blank-tools-{}", std::process::id()));
    std::fs::create_dir_all(&tools).expect("a folder");
    let script = r##"cat > /dev/null
cat > index.html <<'END'
<!doctype html>
<html><body>
<main data-spool-id="page" style="width: 800px; height: 600px; background-color: #ffeedd"><p data-spool-id="hello" style="position: absolute; left: 40px; top: 30px; font-size: 30px">Hello</p><svg data-spool-id="art" class="art" style="position: absolute; left: 0; top: 0; width: 400px; height: 300px" viewBox="0 0 200 150"><g transform="translate(9 80) skewX(-12)"><text font-family="Hiragino Mincho ProN, serif" font-weight="600" font-size="20" fill="#0a0c14">Blue <tspan fill="#1839b8" font-size="28">sky</tspan></text></g><path d="M5 5 C 40 60 80 60 90 9 Z" fill="none" stroke="#1839b8" stroke-width="3"/></svg></main>
</body></html>
END
cat > lamine.yaml <<'END'
version: 1
nodes:
  - id: "page"
    name: "Page"
    kind: "frame"
    parent: null
    file: "index.html"
    selector: "[data-spool-id=\"page\"]"
    children: ["hello"]
  - id: "hello"
    name: "Hello"
    kind: "text"
    parent: "page"
    file: "index.html"
    selector: "[data-spool-id=\"hello\"]"
    children: []
END
echo '{"type":"item.completed","item":{"type":"agent_message","text":""}}'"##;
    let agent = crate::agents::tests::stand_in(&tools, script);
    let (shell, window) =
        crate::engine::ui::test_window(cx, |_, cx| AppShell::new_with_project(None, cx));
    run(&shell, window, "file.new", serde_json::json!({}));
    window.update(|_, cx| shell.update(cx, |shell, _| shell.test_agent(agent)));
    redraw(&shell, window);

    ask(&shell, window, "A page that says hello");
    window.update(|_, cx| shell.update(cx, |shell, cx| shell.test_hear(cx)));
    redraw(&shell, window);

    assert!(window.debug_bounds("ask-trouble").is_none(), "it worked");
    let root = window.update(|_, cx| shell.read(cx).test_project_root());
    let root = root.expect("the design is a project now");
    assert!(root.extension().is_some_and(|ending| ending == "spool"));
    let shown = window.update(|_, cx| {
        let canvas = shell.read(cx).engine_canvas().read(cx);
        canvas.with_session(|session| {
            let doc = session.doc().expect("a design");
            doc.find_by_name("Hello", None).len()
        })
    });
    assert_eq!(shown, 1, "it is on the canvas");
    assert!(
        window.debug_bounds("ask-see-1").is_none(),
        "nothing to compare"
    );
    let page = std::fs::read_to_string(root.join("index.html")).expect("the page");
    assert!(
        page.contains("<main data-spool-id=\"page\" style=\"width: 800px;"),
        "and in the project's files as the agent wrote it: {page}"
    );
    let _ = std::fs::remove_dir_all(&tools);
    let _ = std::fs::remove_dir_all(root);
}
