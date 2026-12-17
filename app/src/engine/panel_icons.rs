//! The Icons panel: the downloaded icon libraries' icons as tiles, searched by
//! name and shown in one variant.
//!
//! Ported from figcraft's `crates/ui-egui/src/panels/icons_panel.rs`. A click
//! places the icon in the middle of the view, at the size and in the colour set
//! above the tiles (`icons.insert`). A library that isn't downloaded yet offers
//! Download; that click is the user's own action, so it also allows downloading
//! icon libraries, which agents can't turn on.
//!
//! Find by drawing opens an area to sketch an icon's shape in with the pointer;
//! while it holds a drawing, the tiles are the icons most like it first
//! (`icons::sketch`, as `icons.sketch`), still narrowed by the search words.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_engine::icons::sketch::SketchError;
use figcraft_engine::icons::{self, Library};
use gpui::{
    div, px, rgb, AnyElement, AppContext, Context, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled,
};
use serde_json::{json, Value};

use crate::theme;

/// The padding around the panel's contents (points).
const PAD: f32 = 16.0;
/// The smallest tile (points); tiles grow to fill a row.
const TILE: f32 = 40.0;
/// The gap between tiles (points).
const GAP: f32 = 4.0;
/// The icon drawn in a tile (points).
const GLYPH: f32 = 24.0;
/// Thumbnails rendered per frame.
const THUMBS_PER_FRAME: usize = 24;
/// Thumbnails kept; past this the cache starts again.
const MAX_THUMBS: usize = 2000;
/// The drawing area's height (points).
const SKETCH_H: f32 = 140.0;

/// What the controls above the tiles are set to.
#[derive(Clone)]
pub struct Choice {
    /// The library's id.
    pub library: &'static str,
    /// The variant shown.
    pub variant: String,
    /// The search words.
    pub query: String,
    /// The size an icon is placed at.
    pub size: f64,
    /// The colour an icon is placed in.
    pub color: figcraft_doc::color::Color,
    /// The colour field's text (kept while it doesn't name a colour).
    pub color_text: String,
    /// Find by drawing is open.
    pub sketching: bool,
    /// The drawing: strokes of points in the drawing area (points from its
    /// top-left).
    pub strokes: Vec<Vec<(f64, f64)>>,
    /// A stroke is being drawn.
    pub drawing: bool,
}

impl Default for Choice {
    fn default() -> Self {
        Self {
            library: "",
            variant: String::new(),
            query: String::new(),
            size: 24.0,
            color: figcraft_doc::color::Color::BLACK,
            color_text: figcraft_doc::color::Color::BLACK.to_hex(),
            sketching: false,
            strokes: Vec::new(),
            drawing: false,
        }
    }
}

/// What a ranking depends on: library, variant, search words and the drawing's
/// points themselves (a new drawing with as many points per stroke is still
/// another drawing).
pub type SketchKey = (&'static str, String, String, Vec<Vec<(f64, f64)>>);

/// The key a drawing is ranked under.
pub fn sketch_key(lib: &'static str, c: &Choice) -> SketchKey {
    (lib, c.variant.clone(), c.query.clone(), c.strokes.clone())
}

/// Add `p` to the drawing, as a new stroke or to the last one, while it has
/// fewer than [`icons::sketch::MAX_POINTS`] points; false (nothing added) once
/// it's full.
pub fn add_point(strokes: &mut Vec<Vec<(f64, f64)>>, p: (f64, f64), new_stroke: bool) -> bool {
    if strokes.iter().map(Vec::len).sum::<usize>() >= icons::sketch::MAX_POINTS {
        return false;
    }
    match strokes.last_mut() {
        Some(last) if !new_stroke => last.push(p),
        _ => strokes.push(vec![p]),
    }
    true
}

/// Carry the stroke being drawn on to `p`, unless `p` is too near its last
/// point to add anything (under a point and a half); false once the drawing is
/// full.
pub fn extend_stroke(strokes: &mut Vec<Vec<(f64, f64)>>, p: (f64, f64)) -> bool {
    if strokes
        .last()
        .and_then(|s| s.last())
        .is_some_and(|q| (p.0 - q.0).hypot(p.1 - q.1) < 1.5)
    {
        return true;
    }
    add_point(strokes, p, false)
}

/// What's wrong with the drawing, in the user's words.
pub fn sketch_problem(e: SketchError) -> &'static str {
    match e {
        SketchError::Empty => "Draw an icon's shape to find icons like it.",
        SketchError::Dot => "That's a single dot. Draw the icon's shape to find icons like it.",
        SketchError::TooManyPoints(_) => {
            "The drawing has too many points. Clear it and draw again."
        }
        SketchError::NotANumber => "The drawing can't be read. Clear it and draw again.",
    }
}

/// The name the panel shows for a variant.
pub fn variant_label(v: &str) -> &'static str {
    match v {
        "thin" => "Thin",
        "light" => "Light",
        "bold" => "Bold",
        "fill" => "Fill",
        "duotone" => "Duotone",
        _ => "Regular",
    }
}

/// A library's name, as the panel shows it.
pub fn library_label(lib: &Library) -> &'static str {
    lib.name
}

/// The tile grid a panel `width` points wide lays out for `count` icons: how many columns, the
/// side of one tile (tiles grow to fill a row) and how many rows.
///
/// The reference's arithmetic, in one place so the drawing and a test agree on it.
pub fn tile_grid(width: f32, count: usize) -> (usize, f32, usize) {
    let cols = (((width - PAD * 2.0 + GAP) / (TILE + GAP)).floor() as usize).max(1);
    let tile = ((width - PAD * 2.0 - GAP * (cols - 1) as f32) / cols as f32).max(TILE);
    (cols, tile, count.div_ceil(cols))
}

/// The Icons panel's width when nothing tells it otherwise: the Inspector's column.
const PANEL_W: f32 = 264.0;

/// What a finished drawing finds: the ranked icon names, or why it couldn't compare.
///
/// `None` while there is nothing to rank: not sketching, nothing drawn, or a
/// stroke still being drawn.
pub fn sketch_hits(lib: &'static Library, choice: &Choice) -> Option<Result<Vec<String>, String>> {
    if !choice.sketching || choice.strokes.is_empty() || choice.drawing {
        return None;
    }
    Some(match icons::sketch::sketch_shape(&choice.strokes) {
        Err(e) => Err(sketch_problem(e).to_owned()),
        Ok(shape) => match icons::sketch::shapes_ready(lib, &choice.variant) {
            None => Err("Getting the icons ready to compare with your drawing…".to_owned()),
            Some(shapes) if shapes.is_empty() => {
                Err("None of these icons could be compared with a drawing. Search them by name instead.".to_owned())
            }
            Some(shapes) => Ok(icons::sketch::rank(&shape, &shapes, &choice.query)
                .into_iter()
                .map(|(name, _)| name.to_string())
                .collect()),
        },
    })
}

/// A drag's own preview: the sketch pad draws no ghost, so it is empty.
struct SketchGhost;

impl gpui::Render for SketchGhost {
    fn render(&mut self, _window: &mut gpui::Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The drawing area: drag in it to sketch an icon's shape.
///
/// A GPUI drag carries the element's bounds, which is what turns the pointer's
/// window position into points from the pad's top-left.
fn sketch_pad<T: IconsHost>(state: &IconsHandle, cx: &mut Context<T>) -> AnyElement {
    let ghost = cx.new(|_| SketchGhost);
    let pad_state = Rc::clone(state);
    let panel = cx.entity();
    div()
        .id("icon-sketch-pad")
        .debug_selector(|| "icon-sketch-pad".to_owned())
        .relative()
        .mx(px(PAD))
        .h(px(SKETCH_H))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::BORDER_SOFT))
        .cursor_crosshair()
        .on_mouse_up(gpui::MouseButton::Left, {
            let up_state = Rc::clone(&pad_state);
            cx.listener(move |_host, _, _, cx| {
                up_state.borrow_mut().choice.drawing = false;
                cx.notify();
            })
        })
        .on_drag((), move |_, _, _, _| ghost.clone())
        .on_drag_move::<()>(move |event, _window, app| {
            let bounds = event.bounds;
            let position = event.event.position;
            let point = (
                f64::from(f32::from(position.x - bounds.origin.x)),
                f64::from(f32::from(position.y - bounds.origin.y)),
            );
            let mut panel_state = pad_state.borrow_mut();
            if panel_state.choice.drawing {
                panel_state.choice.drawing = extend_stroke(&mut panel_state.choice.strokes, point);
            } else {
                panel_state.choice.drawing =
                    add_point(&mut panel_state.choice.strokes, point, true);
            }
            drop(panel_state);
            panel.update(app, |_, cx| cx.notify());
        })
        .into_any_element()
}

/// The sketch controls: Find by drawing, Clear drawing, the pad and why a drawing
/// could not be ranked.
fn sketch_controls<T: IconsHost>(state: &IconsHandle, cx: &mut Context<T>) -> AnyElement {
    let (sketching, drawn) = {
        let state = state.borrow();
        (state.choice.sketching, !state.choice.strokes.is_empty())
    };
    let toggle = {
        let state = Rc::clone(state);
        div()
            .id("icon-sketch-toggle")
            .debug_selector(|| "icon-sketch-toggle".to_owned())
            .h(px(20.0))
            .px(px(6.0))
            .rounded_md()
            .flex()
            .items_center()
            .text_xs()
            .text_color(rgb(if sketching {
                theme::tokens_now().text
            } else {
                theme::tokens_now().text_tertiary
            }))
            .bg(rgb(if sketching {
                theme::tokens_now().selected_row
            } else {
                theme::tokens_now().field
            }))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .child("Find by drawing")
            .on_click(cx.listener(move |_host, _, _, cx| {
                let mut panel_state = state.borrow_mut();
                panel_state.choice.sketching = !panel_state.choice.sketching;
                panel_state.choice.drawing = false;
                cx.notify();
            }))
    };
    let clear = {
        let state = Rc::clone(state);
        div()
            .id("icon-sketch-clear")
            .debug_selector(|| "icon-sketch-clear".to_owned())
            .h(px(20.0))
            .px(px(6.0))
            .rounded_md()
            .flex()
            .items_center()
            .text_xs()
            .text_color(rgb(theme::tokens_now().text_tertiary))
            .bg(rgb(theme::tokens_now().field))
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .child("Clear drawing")
            .on_click(cx.listener(move |_host, _, _, cx| {
                let mut panel_state = state.borrow_mut();
                panel_state.choice.strokes.clear();
                panel_state.choice.drawing = false;
                cx.notify();
            }))
    };
    let why = {
        let state = state.borrow();
        match icons::LIBRARIES
            .iter()
            .find(|lib| lib.id == state.choice.library)
        {
            Some(lib) => match sketch_hits(lib, &state.choice) {
                Some(Err(why)) => Some(why),
                _ => None,
            },
            None => None,
        }
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px(px(PAD))
                .child(toggle)
                .children(drawn.then_some(clear)),
        )
        .children(sketching.then(|| sketch_pad(state, cx)))
        .children(why.map(|why| {
            div()
                .px(px(PAD))
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(why)
        }))
        .into_any_element()
}

/// What a surface hosting the Icons panel must be able to do.
pub trait IconsHost: Sized + 'static {
    /// Place an icon in the middle of the view (`icons.insert`).
    fn insert_icon(&mut self, params: Value, cx: &mut Context<Self>);
    /// Download a library's icons (`icons.download`), allowing downloads first: it is the
    /// user's own click. An error is the surface's to show.
    fn download_icon_library(&mut self, library: &'static str, cx: &mut Context<Self>);
}

/// The panel's own state: the controls and the search field's focus.
pub struct IconsPanelState {
    /// The controls above the tiles.
    pub choice: Choice,
    /// The search field's keyboard focus, made once.
    focus: Option<FocusHandle>,
    /// The size field's keyboard focus, made once.
    size_focus: Option<FocusHandle>,
    /// The text of an open size edit, before it parses back into the model.
    size_text: Option<String>,
    /// The colour field's keyboard focus, made once.
    color_focus: Option<FocusHandle>,
}

impl Default for IconsPanelState {
    fn default() -> Self {
        Self {
            choice: Choice::default(),
            focus: None,
            size_focus: None,
            size_text: None,
            color_focus: None,
        }
    }
}

/// The shared state a surface holds for the panel.
pub type IconsHandle = Rc<RefCell<IconsPanelState>>;

/// The search field's focus, made once.
fn search_focus<T: IconsHost>(state: &IconsHandle, cx: &mut Context<T>) -> FocusHandle {
    let mut state = state.borrow_mut();
    state.focus.get_or_insert_with(|| cx.focus_handle()).clone()
}

/// Type into or delete from the search field.
fn edit_query<T: IconsHost>(
    state: &IconsHandle,
    key: &str,
    typed: Option<&str>,
    cx: &mut Context<T>,
) {
    let mut state = state.borrow_mut();
    match key {
        "backspace" => {
            state.choice.query.pop();
        }
        _ => match typed.filter(|typed| typed.chars().count() == 1) {
            Some(typed) => state.choice.query.push_str(typed),
            None => return,
        },
    }
    cx.notify();
}

/// Type into or delete from the size field; a parseable edit writes the size back,
/// clamped as the reference clamps it.
fn edit_size<T: IconsHost>(
    state: &IconsHandle,
    key: &str,
    typed: Option<&str>,
    cx: &mut Context<T>,
) {
    let mut state = state.borrow_mut();
    let mut buffer = state
        .size_text
        .clone()
        .unwrap_or_else(|| format!("{}", state.choice.size));
    match key {
        "backspace" => {
            buffer.pop();
        }
        "escape" => {
            state.size_text = None;
            cx.notify();
            return;
        }
        _ => match typed.filter(|typed| typed.chars().all(|c| c.is_ascii_digit() || c == '.')) {
            Some(typed) => buffer.push_str(typed),
            None => return,
        },
    }
    if let Ok(value) = buffer.trim().parse::<f64>() {
        state.choice.size = value.clamp(1.0, 4096.0);
    }
    state.size_text = Some(buffer);
    cx.notify();
}

/// Type into or delete from the colour field; text that names a colour sets it, and
/// unreadable text is kept so it can be finished.
fn edit_color<T: IconsHost>(
    state: &IconsHandle,
    key: &str,
    typed: Option<&str>,
    cx: &mut Context<T>,
) {
    let mut state = state.borrow_mut();
    match key {
        "backspace" => {
            state.choice.color_text.pop();
        }
        "escape" => {
            state.choice.color_text = state.choice.color.to_hex();
        }
        _ => match typed.filter(|typed| typed.chars().count() == 1) {
            Some(typed) => state.choice.color_text.push_str(typed),
            None => return,
        },
    }
    if let Some(color) = figcraft_doc::color::Color::from_hex_or_name(&state.choice.color_text) {
        state.choice.color = color.with_alpha(1.0);
    }
    cx.notify();
}

/// The search field: its text or its hint, and the keys it takes.
fn text_field<T: IconsHost>(
    id: &'static str,
    focus: &FocusHandle,
    text: &str,
    placeholder: &str,
    on_key: impl Fn(&mut T, &str, Option<&str>, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<gpui::Div> {
    let empty = text.is_empty();
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex()
        .items_center()
        .h(px(24.0))
        .px(px(8.0))
        .mx(px(PAD))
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

/// The library picker: one button per library, the chosen one lit.
fn library_picker<T: IconsHost>(
    state: &IconsHandle,
    libraries: &[&'static Library],
    cx: &mut Context<T>,
) -> Stateful<gpui::Div> {
    let chosen = state.borrow().choice.library;
    let mut row = div()
        .id("icon-libraries")
        .debug_selector(|| "icon-libraries".to_owned())
        .flex()
        .items_center()
        .flex_wrap()
        .gap_1()
        .px(px(PAD));
    for lib in libraries {
        let (id, name) = (lib.id, lib.name);
        let click_state = Rc::clone(state);
        row = row.child(
            div()
                .id(SharedString::from(format!("icon-library-{id}")))
                .debug_selector(move || format!("icon-library-{id}"))
                .h(px(20.0))
                .px(px(6.0))
                .rounded_md()
                .flex()
                .items_center()
                .text_xs()
                .text_color(rgb(if chosen == id {
                    theme::tokens_now().text
                } else {
                    theme::tokens_now().text_tertiary
                }))
                .bg(rgb(if chosen == id {
                    theme::tokens_now().selected_row
                } else {
                    theme::tokens_now().field
                }))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .child(name)
                .on_click(cx.listener(move |_: &mut T, _, _, cx| {
                    click_state.borrow_mut().choice.library = id;
                    cx.notify();
                })),
        );
    }
    row
}

/// The variant picker: one button per variant of `lib`.
fn variant_picker<T: IconsHost>(
    state: &IconsHandle,
    lib: &'static Library,
    cx: &mut Context<T>,
) -> Stateful<gpui::Div> {
    let chosen = state.borrow().choice.variant.clone();
    let mut row = div()
        .id("icon-variants")
        .debug_selector(|| "icon-variants".to_owned())
        .flex()
        .items_center()
        .flex_wrap()
        .gap_1()
        .px(px(PAD));
    for variant in lib.variants {
        let variant = *variant;
        let click_state = Rc::clone(state);
        row = row.child(
            div()
                .id(SharedString::from(format!("icon-variant-{variant}")))
                .debug_selector(move || format!("icon-variant-{variant}"))
                .h(px(20.0))
                .px(px(6.0))
                .rounded_md()
                .flex()
                .items_center()
                .text_xs()
                .text_color(rgb(if chosen == variant {
                    theme::tokens_now().text
                } else {
                    theme::tokens_now().text_tertiary
                }))
                .bg(rgb(if chosen == variant {
                    theme::tokens_now().selected_row
                } else {
                    theme::tokens_now().field
                }))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .child(variant_label(variant))
                .on_click(cx.listener(move |_: &mut T, _, _, cx| {
                    click_state.borrow_mut().choice.variant = variant.to_owned();
                    cx.notify();
                })),
        );
    }
    row
}

/// The Icons panel: the tiles of the chosen library and variant, and the
/// download note when none is installed.
///
/// The controls (library, variant, search, size, colour), the sketch pad and
/// the download offer are not drawn yet; the tiles are the reference's grid,
/// glyphs and insert.
pub fn icons_panel<T: IconsHost>(state: &IconsHandle, cx: &mut Context<T>) -> AnyElement {
    let focus = search_focus(state, cx);
    let query = state.borrow().choice.query.clone();
    let search_state = Rc::clone(state);
    let search = text_field(
        "icon-search",
        &focus,
        &query,
        "Search icons",
        move |_host, key, typed, cx| edit_query(&search_state, key, typed, cx),
        cx,
    );
    let size_focus = {
        let mut state = state.borrow_mut();
        state
            .size_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    };
    let size_shown = {
        let state = state.borrow();
        state
            .size_text
            .clone()
            .unwrap_or_else(|| format!("{}", state.choice.size))
    };
    let size_state = Rc::clone(state);
    let size_field = text_field(
        "icon-size",
        &size_focus,
        &size_shown,
        "24",
        move |_host, key, typed, cx| edit_size(&size_state, key, typed, cx),
        cx,
    );
    let color_focus = {
        let mut state = state.borrow_mut();
        state
            .color_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    };
    let (color, color_text) = {
        let state = state.borrow();
        (state.choice.color, state.choice.color_text.clone())
    };
    let color_state = Rc::clone(state);
    let color_field = text_field(
        "icon-color",
        &color_focus,
        &color_text,
        "#000000",
        move |_host, key, typed, cx| edit_color(&color_state, key, typed, cx),
        cx,
    );
    let color_row = div()
        .flex()
        .items_center()
        .gap_2()
        .pl(px(PAD))
        .child(div().w(px(16.0)).h(px(16.0)).rounded_sm().bg(rgb(
            u32::from_str_radix(color.to_hex().trim_start_matches('#'), 16).unwrap_or(0),
        )))
        .child(color_field);
    let installed: Vec<&'static Library> = icons::LIBRARIES
        .iter()
        .filter(|lib| icons::installed(lib))
        .collect();
    // The download offer: each library not on this computer, with its progress or button.
    let mut downloads = div().flex().flex_col().gap_1().px(px(PAD)).py(px(4.0));
    let mut missing = 0;
    for lib in icons::LIBRARIES.iter() {
        if icons::installed(lib) {
            continue;
        }
        missing += 1;
        let download = icons::download_state(lib);
        let id = lib.id;
        let label = format!("{} ({})", lib.name, lib.licence);
        let action = match &download {
            Some(figcraft_engine::fonts::Download::Running { done, total }) => {
                let percent = (done * 100).checked_div(*total).unwrap_or(0);
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_secondary))
                    .child(format!("Downloading\u{2026} {percent}%"))
                    .into_any_element()
            }
            _ => {
                let again = matches!(download, Some(figcraft_engine::fonts::Download::Failed(_)));
                div()
                    .id(SharedString::from(format!("icon-download-{id}")))
                    .debug_selector(move || format!("icon-download-{id}"))
                    .h(px(20.0))
                    .px(px(6.0))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .bg(rgb(theme::tokens_now().field))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                    .child(if again { "Try again" } else { "Download" })
                    .on_click(
                        cx.listener(move |host: &mut T, _, _, cx| {
                            host.download_icon_library(id, cx)
                        }),
                    )
                    .into_any_element()
            }
        };
        downloads = downloads.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(theme::tokens_now().text))
                        .child(label),
                )
                .child(action),
        );
        if let Some(figcraft_engine::fonts::Download::Failed(error)) = &download {
            downloads = downloads.child(
                div()
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(error.clone()),
            );
        }
    }
    if missing > 0 {
        downloads = downloads.child(
            div()
                .text_xs()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(
                    "Each library downloads once from the npm registry and stays on this computer.",
                ),
        );
    }
    let Some(lib) = installed
        .iter()
        .find(|lib| lib.id == state.borrow().choice.library)
        .or(installed.first())
        .copied()
    else {
        return div()
            .flex()
            .flex_col()
            .gap_1()
            .child(search)
            .child(size_field)
            .child(color_row)
            .child(downloads)
            .child(sketch_controls(state, cx))
            .child(
                div()
                    .p(px(PAD))
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child(
                        "Download an icon library to search its icons and place them in your design.",
                    ),
            )
            .into_any_element();
    };
    let variant = {
        let mut state = state.borrow_mut();
        let choice = &mut state.choice;
        choice.library = lib.id;
        if !lib.variants.contains(&choice.variant.as_str()) {
            choice.variant = lib.variants[0].to_owned();
        }
        choice.variant.clone()
    };
    let (query, color, size) = {
        let state = state.borrow();
        (
            state.choice.query.clone(),
            state.choice.color,
            state.choice.size,
        )
    };
    let names = icons::names(lib, &variant);
    // A finished drawing ranks the icons; a search or an unrankable drawing lists them.
    let found: Vec<String> = match {
        let state = state.borrow();
        sketch_hits(lib, &state.choice)
    } {
        Some(Ok(hits)) => hits,
        _ => icons::search(&names, &query)
            .into_iter()
            .map(str::to_owned)
            .collect(),
    };
    let (_, tile, _) = tile_grid(PANEL_W, found.len());
    let mut grid = div()
        .id("icon-tiles")
        .debug_selector(|| "icon-tiles".to_owned())
        .flex()
        .flex_wrap()
        .gap(px(GAP))
        .px(px(PAD))
        .py(px(8.0));
    for name in found {
        let svg = icons::svg(lib, &variant, &name, color).unwrap_or_default();
        let insert_state = Rc::clone(state);
        let (insert_variant, insert_name) = (variant.clone(), name.clone());
        let lib_id = lib.id;
        let debug_name = name.clone();
        grid = grid.child(
            div()
                .id(SharedString::from(format!("icon-tile-{name}")))
                .debug_selector(move || format!("icon-tile-{debug_name}"))
                .w(px(tile))
                .h(px(tile))
                .rounded_md()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
                .child(gpui::svg().data(svg.as_bytes()).w(px(GLYPH)).h(px(GLYPH)))
                .on_click(cx.listener(move |host: &mut T, _, _, cx| {
                    let color = insert_state.borrow().choice.color.to_css_hex();
                    host.insert_icon(
                        json!({
                            "library": lib_id,
                            "variant": insert_variant,
                            "name": insert_name,
                            "size": size,
                            "color": color,
                        }),
                        cx,
                    );
                })),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(search)
        .child(size_field)
        .child(color_row)
        .child(downloads)
        .child(sketch_controls(state, cx))
        .child(library_picker(state, &installed, cx))
        .child(variant_picker(state, lib, cx))
        .child(grid)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wider_panel_holds_more_tiles() {
        let (narrow, ..) = tile_grid(320.0, 10);
        let (wide, ..) = tile_grid(900.0, 10);
        assert!(wide > narrow, "{wide} columns at 900, {narrow} at 320");
    }

    #[test]
    fn the_tiles_fill_the_row() {
        let width = 500.0;
        let (cols, tile, _) = tile_grid(width, 100);
        let used = 2.0 * PAD + cols as f32 * tile + GAP * (cols - 1) as f32;
        assert!((used - width).abs() < 1e-3, "{used} for {width}");
    }

    #[test]
    fn a_narrow_panel_still_has_one_column_of_a_whole_tile() {
        let (cols, tile, _) = tile_grid(20.0, 3);
        assert_eq!(cols, 1);
        assert_eq!(tile, TILE.max(20.0 - 2.0 * PAD));
    }

    #[test]
    fn the_rows_hold_every_icon_and_no_more() {
        for count in [0, 1, 7, 8, 9, 100] {
            let (cols, _, rows) = tile_grid(400.0, count);
            assert!(rows * cols >= count);
            assert!(rows == 0 || (rows - 1) * cols < count);
            assert_eq!(rows, count.div_ceil(cols));
        }
    }

    // ── The panel, in a real window ──────────────────────────────────────────

    use gpui::{point, size, Entity, Modifiers, Render, VisualTestContext, Window};

    struct Host {
        state: IconsHandle,
    }

    impl IconsHost for Host {
        fn insert_icon(&mut self, _params: Value, _cx: &mut Context<Self>) {}

        fn download_icon_library(&mut self, _library: &'static str, _cx: &mut Context<Self>) {}
    }

    impl Render for Host {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            icons_panel(&self.state, cx)
        }
    }

    /// Draw the panel and settle.
    fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
        window.draw(
            point(px(0.0), px(0.0)),
            size(px(264.0), px(500.0)),
            |_, _| root.clone().into_any_element(),
        );
        window.run_until_parked();
    }

    /// Click an element the panel draws.
    fn click(window: &mut VisualTestContext, selector: &'static str) {
        let bounds = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("the panel draws {selector}"));
        window.simulate_click(bounds.center(), Modifiers::none());
        window.run_until_parked();
    }

    /// One keystroke at whatever has the focus.
    fn press(window: &mut VisualTestContext, key: &str) {
        let keystroke = gpui::Keystroke::parse(key).expect("a keystroke");
        window.update(|window, cx| window.dispatch_keystroke(keystroke, cx));
        window.run_until_parked();
    }

    #[gpui::test]
    fn the_search_field_takes_typing(cx: &mut gpui::TestAppContext) {
        let (root, window) = cx.add_window_view(|_, _| Host {
            state: Rc::new(RefCell::new(IconsPanelState::default())),
        });
        draw(&root, window);
        click(window, "icon-search");
        press(window, "a");
        press(window, "b");
        press(window, "backspace");
        assert_eq!(
            root.read_with(cx, |host, _| host.state.borrow().choice.query.clone()),
            "a",
            "the field edits the query"
        );
    }

    #[gpui::test]
    fn the_size_field_writes_the_size(cx: &mut gpui::TestAppContext) {
        let (root, window) = cx.add_window_view(|_, _| Host {
            state: Rc::new(RefCell::new(IconsPanelState::default())),
        });
        draw(&root, window);
        click(window, "icon-size");
        press(window, "backspace");
        press(window, "backspace");
        press(window, "5");
        press(window, "0");
        assert_eq!(
            root.read_with(cx, |host, _| host.state.borrow().choice.size),
            50.0,
            "the field writes the size it shows"
        );
    }

    #[gpui::test]
    fn the_sketch_toggle_opens_and_closes_the_pad(cx: &mut gpui::TestAppContext) {
        let (root, window) = cx.add_window_view(|_, _| Host {
            state: Rc::new(RefCell::new(IconsPanelState::default())),
        });
        draw(&root, window);
        assert!(window.debug_bounds("icon-sketch-pad").is_none());
        click(window, "icon-sketch-toggle");
        draw(&root, window);
        assert!(window.debug_bounds("icon-sketch-pad").is_some());
        click(window, "icon-sketch-toggle");
        draw(&root, window);
        assert!(window.debug_bounds("icon-sketch-pad").is_none());
    }

    #[test]
    fn a_drawing_is_ranked_only_when_it_is_finished() {
        let lib = &icons::LIBRARIES[0];
        let mut choice = Choice::default();
        assert_eq!(sketch_hits(lib, &choice), None, "not sketching");
        choice.sketching = true;
        assert_eq!(sketch_hits(lib, &choice), None, "nothing drawn");
        choice.strokes.push(vec![(0.0, 0.0), (10.0, 10.0)]);
        choice.drawing = true;
        assert_eq!(sketch_hits(lib, &choice), None, "still drawing");
    }

    #[gpui::test]
    fn the_color_field_sets_the_color(cx: &mut gpui::TestAppContext) {
        let (root, window) = cx.add_window_view(|_, _| Host {
            state: Rc::new(RefCell::new(IconsPanelState::default())),
        });
        draw(&root, window);
        click(window, "icon-color");
        for _ in 0..6 {
            press(window, "backspace");
        }
        for key in ["f", "f", "f", "f", "0", "0"] {
            press(window, key);
        }
        let color = root.read_with(cx, |host, _| host.state.borrow().choice.color.to_hex());
        assert_eq!(color.to_lowercase(), "ffff00");
    }
}
