mod agents;
mod brand;
mod canvas_render;
mod cascade;
mod commands;
mod diagnostics;
pub mod engine;
mod engine_project;
mod inspector;
#[cfg(test)]
mod interaction_window_tests;
mod lifecycle;
pub mod project_bundle;
mod project_open;
mod project_save;
mod recovery;
mod shell;
pub mod source_binding;
pub mod source_document;
mod spool_project;
mod theme;
mod tools;

use gpui::{px, size, App, AppContext, Bounds, TitlebarOptions, WindowBounds, WindowOptions};
use gpui_platform::application;

fn main() {
    // Resolved before the application starts, because it is the one piece of
    // launch state that decides what the window shows. Two projects on the
    // command line is a mistake worth reporting rather than resolving by taking
    // the first one.
    let requested = match spool_project::requested_from_args(std::env::args()) {
        Ok(requested) => requested,
        Err(error) => {
            eprintln!("spool_project_request failed: {error}");
            None
        }
    };

    // The prebuilt components load their icons from this source; without it they draw blank.
    // Ely's own files (its icons and IBM Plex) come first, every other path from GPUI Kit's.
    application()
        .with_assets(ely_core::Assets::before(gpui_kit_assets::Assets))
        .run(|cx: &mut App| {
            lifecycle::install(cx);
            // INDEX THE SYSTEM FONTS, so text can be shaped at all.
            //
            // The engine's font database is empty until it is scanned, and an empty
            // database means no face to shape a text layer with -- the layer draws
            // nothing, and the typography panel's family list is empty. The scan is
            // ON DEMAND, so it happens the first time a font is actually needed
            // rather than at startup.
            figcraft_text::scan_system_fonts_on_demand();
            let bounds = Bounds::centered(None, size(px(1480.0), px(960.0)), cx);
            let open = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    // The reference's inset title bar on macOS: the window buttons sit
                    // in the tab bar, which leaves 68 pt for them. They are 14 pt high, so
                    // this centres them in it.
                    titlebar: Some(TitlebarOptions {
                        title: Some("Spool".into()),
                        appears_transparent: true,
                        traffic_light_position: Some(gpui::point(
                            px(14.0),
                            px((engine::tabs::TAB_HEIGHT - 14.0) / 2.0),
                        )),
                    }),
                    ..Default::default()
                },
                move |_, cx| {
                    cx.new(|cx| {
                        let mut shell = shell::AppShell::new_with_project(requested.clone(), cx);
                        shell.start_on_home();
                        shell
                    })
                },
            );
            // GPUI 0.3 opens the window asynchronously; a Spool with no window is useless, so a
            // failure is still fatal, as it was when `open_window` returned the handle directly.
            cx.spawn(async move |_| open.await.expect("failed to open Spool window"))
                .detach();
            cx.activate(true);
        });
}
