//! `ui.inspect`: the editor state Spool has, as JSON.
//!
//! The reference is figcraft's `FigApp::inspect` (`ui-egui/src/app/control.rs`)
//! together with the presenter's and panel models' own inspection. The keys
//! copied here are, in the reference's order of meaning:
//!
//! - `presenting`, `presenter`, `presentOptions` — from [`Presenter`]'s
//!   getters and [`Presenter::media_json`];
//! - `variables` — from the Variables section's [`VariablesModel`];
//! - `comments` — from the Comments panel's [`CommentsPanelState`];
//! - `tool`, `cursor`, `panels`, `status`, `lastError`, `importReport`,
//!   `canvas` — the shell's own state, passed in by the caller.
//!
//! # What is left out, and why
//!
//! The reference reports far more than Spool has state for. These keys are
//! deliberately absent rather than invented: `rightTab`, `leftTab`, `home`,
//! `online`, `tabs`, `homeSection`, `homeRecents`, `dark`, `focus`,
//! `reduceMotion`, `preview`, `mainMenu`, `palette`, `versionHistory`,
//! `branchReview`, `devCompare`, `devFocus`, `annotationFilter`,
//! `colorProfileDialog`, `stylePicker`, `stylePickerView`, `textPreview`,
//! `frameMs`, `renderMs`, `framesDrawn`, `repaintCauses`, `live`, `window`,
//! `windows`, `previewWindow`, `presentWindow`, `homeSearch`, `homeProjects`,
//! `session`, `navBar`, `uiScale`, `pendingOpens`, `missingFonts`, `presentTabs`,
//! `viewOnly`, `frameTimes`, `notices` and `versionCompare`.
//!
//! Within a kept key, a reference field Spool has no state for is left out too:
//! the presenter has no `name`, `start`, `history`, `overlays`, `waiting`,
//! `scroll`, `scrollRange`, `device`, `landscape`, `deviceColor`, `viewport`,
//! `frameSize`, `responsive`, `zoom`, `panRange`, `flinging`, `hotspots`,
//! `hotspotHints` (it is in `presentOptions`), `inspected`, `linkNotice`'s
//! skip-offering rule is kept as `skip`, or `presenter`'s `inspect` layer. The
//! comments object has no `open`, `draft`, `draftArea`, `editing` or `mentions`;
//! the variables object is Spool's model (collections, modes, bound fields)
//! rather than the reference's single "the editor is open" bool, because the
//! model is the state Spool keeps.
//!
//! `presenter.media` is Spool's addition: the video fills of the presented
//! screen and its overlays, which the reference keeps out of `ui.inspect`.

use figcraft_engine::tools::Cursor;
use serde_json::{json, Value};

use super::canvas::cursor_name;
use super::dialog_import_report::Report;
use super::panel_comments::{CommentsMenu, CommentsPanelState};
use super::panel_variables::VariablesModel;
use super::present::{LinkNotice, LinkTarget, Options, Presenter};
use super::present_chrome::NavMenu;
use super::present_layout::PresentScale;

/// The frame statistics: how many frames drew, what asked for them and how long
/// they took - the reference's `framesDrawn`, `repaintCauses` and `frameTimes`.
/// The causes are Spool's diagnostic kinds rather than the reference's call
/// sites, since GPUI reports none.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameStatsInspect {
    /// Frames drawn since the start (or the last `ui.set` reset).
    pub frames: u64,
    /// Every kind that asked for a frame, with how often, most frequent first.
    pub causes: Vec<(&'static str, u64)>,
    /// Timed frames, their mean milliseconds and the longest.
    pub timed: u64,
    pub mean_ms: f64,
    pub max_ms: f64,
}

/// The left and right panels' widths, and whether the left one is closed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PanelsInspect {
    pub left: f32,
    pub right: f32,
    pub left_collapsed: bool,
}

/// The canvas state `ui.inspect` reports: its rectangle and the share of it
/// the page colour alone covered last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CanvasInspect {
    /// `[x0, y0, x1, y1]` in window points.
    pub rect: Option<[f32; 4]>,
    pub uncovered: Option<f32>,
}

/// The state `ui.inspect` reads. Every field the caller has no state for is
/// `None`, and a derived `Default` is the empty inspection.
#[derive(Default)]
pub struct Inspect<'a> {
    pub presenter: Option<&'a Presenter>,
    pub variables: Option<&'a VariablesModel>,
    pub comments: Option<&'a CommentsPanelState>,
    pub tool: Option<&'a str>,
    pub cursor: Option<Cursor>,
    pub panels: PanelsInspect,
    pub status: Option<&'a str>,
    pub last_error: Option<&'a str>,
    pub import_report: Option<&'a Report>,
    pub canvas: CanvasInspect,
    pub frame_stats: FrameStatsInspect,
}

impl Inspect<'_> {
    /// The `ui.inspect` result.
    pub fn json(&self) -> Value {
        let presenter = self.presenter;
        json!({
            "presenting": presenter.is_some(),
            "presenter": presenter.map(presenter_json),
            "presentOptions": presenter.map(|p| present_options_json(p.options())),
            "variables": self.variables.map(variables_json),
            "comments": self.comments.map(comments_json),
            "tool": self.tool,
            "cursor": self.cursor.map(cursor_name),
            "panels": {
                "left": self.panels.left,
                "right": self.panels.right,
                "leftCollapsed": self.panels.left_collapsed,
            },
            "status": self.status,
            "lastError": self.last_error,
            "importReport": self.import_report.map(Report::inspect),
            "canvas": {
                "rect": self.canvas.rect,
                "uncovered": self.canvas.uncovered,
            },
            "framesDrawn": self.frame_stats.frames,
            "repaintCauses": self
                .frame_stats
                .causes
                .iter()
                .map(|(at, count)| json!({ "at": at, "count": count }))
                .collect::<Vec<_>>(),
            "frameTimes": {
                "frames": self.frame_stats.timed,
                "meanMs": self.frame_stats.mean_ms,
                "maxMs": self.frame_stats.max_ms,
            },
        })
    }
}

fn scale_id(scale: PresentScale) -> &'static str {
    match scale {
        PresentScale::Fit => "fit",
        PresentScale::FitWidth => "fitWidth",
        PresentScale::Fill => "fill",
        PresentScale::Actual => "actual",
    }
}

fn present_options_json(options: Options) -> Value {
    json!({
        "scale": scale_id(options.scale),
        "deviceFrame": options.device_frame,
        "comments": options.comments,
        "hotspotHints": options.hotspot_hints,
        "hideUi": options.hide_ui,
    })
}

fn link_notice_json(notice: &LinkNotice) -> Value {
    json!({
        "url": &notice.url,
        "target": match notice.target {
            LinkTarget::SameTab => "sameTab",
            LinkTarget::NewTab => "newTab",
        },
        "skip": notice.skip,
    })
}

fn menu_id(menu: NavMenu) -> &'static str {
    match menu {
        NavMenu::Device => "device",
        NavMenu::Scale => "scale",
    }
}

fn presenter_json(presenter: &Presenter) -> Value {
    let pan = presenter.pan();
    let options = presenter.options();
    let panels = presenter.panels();
    json!({
        "current": presenter.current(),
        "frames": presenter.frames(),
        "pan": [pan.x, pan.y],
        "flashing": presenter.flashing(presenter.clock()),
        "menu": presenter.menu().map(menu_id),
        "linkNotice": presenter.link_notice().map(link_notice_json),
        "inspect": panels.inspect,
        "hideUi": options.hide_ui,
        "media": presenter.media_json(),
    })
}

fn variables_json(model: &VariablesModel) -> Value {
    json!({
        "selection": model.ids,
        "collections": model.collections.iter().map(|collection| json!({
            "id": &collection.id,
            "name": &collection.name,
            "modes": collection.modes.iter().map(|mode| json!({
                "id": &mode.id,
                "name": &mode.name,
            })).collect::<Vec<_>>(),
            "variables": collection.variables.len(),
        })).collect::<Vec<_>>(),
        "bindings": model.bindings.iter().map(|binding| binding.field.as_str()).collect::<Vec<_>>(),
    })
}

fn comments_json(state: &CommentsPanelState) -> Value {
    json!({
        "filter": state.filter.id(),
        "sort": state.sort.id(),
        "search": &state.query,
        "menu": match &state.menu {
            Some(CommentsMenu::Header) => json!("header"),
            Some(CommentsMenu::Thread(id)) => json!({"thread": id}),
            None => Value::Null,
        },
    })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;
    use std::sync::Arc;

    use crate::engine::present::Host;
    use figcraft_doc::Document;

    use super::*;

    struct NoHost;

    impl Host for NoHost {
        fn exit(&self) {}

        fn open_link(&self, _url: &str) {}
    }

    #[test]
    fn without_a_presenter_there_is_no_player_state() {
        let value = Inspect::default().json();

        assert_eq!(value["presenting"], json!(false));
        assert_eq!(value["presenter"], Value::Null);
        assert_eq!(value["presentOptions"], Value::Null);
        assert_eq!(value["variables"], Value::Null);
        assert_eq!(value["comments"], Value::Null);
        assert_eq!(value["tool"], Value::Null);
        assert_eq!(value["cursor"], Value::Null);
        assert_eq!(value["panels"]["leftCollapsed"], json!(false));
        assert_eq!(value["status"], Value::Null);
        assert_eq!(value["lastError"], Value::Null);
        assert_eq!(value["importReport"], Value::Null);
        assert_eq!(value["canvas"]["rect"], Value::Null);
        assert_eq!(value["canvas"]["uncovered"], Value::Null);
    }

    #[test]
    fn a_presenter_reports_the_player_and_its_options() {
        let doc = Arc::new(Document::new("inspect"));
        let page = doc.pages[0];
        let presenter = Presenter::start(&doc, page, 0.0, Rc::new(NoHost));

        let value = Inspect {
            presenter: Some(&presenter),
            ..Inspect::default()
        }
        .json();

        assert_eq!(value["presenting"], json!(true));
        assert_eq!(value["presenter"]["current"], json!(page));
        assert!(value["presenter"]["frames"].is_array());
        assert!(value["presenter"]["media"].is_array());
        assert_eq!(value["presenter"]["pan"], json!([0.0, 0.0]));
        assert_eq!(value["presentOptions"]["scale"], json!("fit"));
        assert_eq!(value["presentOptions"]["deviceFrame"], json!(true));
        assert_eq!(value["presentOptions"]["comments"], json!(false));
        assert_eq!(value["presentOptions"]["hotspotHints"], json!(true));
        assert_eq!(value["presentOptions"]["hideUi"], json!(false));
    }

    #[test]
    fn the_shell_state_is_copied_under_the_reference_keys() {
        let value = Inspect {
            tool: Some("move"),
            cursor: Some(Cursor::Crosshair),
            panels: PanelsInspect {
                left: 240.0,
                right: 280.0,
                left_collapsed: true,
            },
            status: Some("ready"),
            last_error: Some("nothing"),
            canvas: CanvasInspect {
                rect: Some([0.0, 0.0, 800.0, 600.0]),
                uncovered: Some(0.25),
            },
            ..Inspect::default()
        }
        .json();

        assert_eq!(value["tool"], json!("move"));
        assert_eq!(value["cursor"], json!("crosshair"));
        assert_eq!(
            value["panels"],
            json!({"left": 240.0, "right": 280.0, "leftCollapsed": true})
        );
        assert_eq!(value["status"], json!("ready"));
        assert_eq!(value["lastError"], json!("nothing"));
        assert_eq!(
            value["canvas"],
            json!({"rect": [0.0, 0.0, 800.0, 600.0], "uncovered": 0.25})
        );
    }
}
