//! The Export dialog: choosing formats, suffixes and previews for the selection.
//!
//! Ported from figcraft's `ui-egui/src/dialogs/export.rs`. The dialog is the
//! File > Export sheet: the files the layers' own export settings would write,
//! one-off presets for the selection (or the page) as one file, the PDF print
//! options, the app project layouts, the page's motion timeline when it has
//! one, and the whole file as `.fig` (or a board as `.jam`).
//!
//! # What this module owns
//!
//! 1. [`ExportDialogModel`] - what the dialog shows: the layers it exports,
//!    the files their settings make, the presets, the size and suffix being
//!    drafted for the selected preset, the preview file name, the print
//!    options, and whether there is a board or an animation to offer.
//! 2. [`export_dialog`] - the drawing of that model, as a card in the shell.
//!
//! # The engine owns the document
//!
//! Nothing here writes a file itself. Every export is an engine command -
//! `file.export`, `file.exportLayers` or `motion.export` - carried by an
//! [`ExportRequest`] that names the command, its parameters and what it
//! writes. The host picks the file or folder and runs the command, so a click
//! in the dialog and a call from the CLI are the same operation.
//!
//! # What is not here
//!
//! The dialog cannot pick a file: Spool has no platform file dialog in this
//! crate yet, so the host ([`ExportHost`]) receives the request with the
//! suggested name and the extension, and it is the host's job to ask the user
//! where to put it and to execute the command. That keeps the dialog testable
//! in a window without a platform dialog, and keeps the choice of file dialog
//! outside the engine's operation surface.

use std::cell::RefCell;
use std::rc::Rc;

use figcraft_doc::{Document, ExportFormat, ExportSetting, ExportSize, NodeId, PrintSettings};
use figcraft_engine::Session;
use figcraft_engine::board::is_board;
use figcraft_engine::cmd::file::{ExportJob, export_jobs, exportable_layers};
use gpui::prelude::*;
use gpui::{AnyElement, Context, Div, FocusHandle, SharedString, Stateful, div, px, rgb};
use serde_json::{Value, json};

use crate::theme;

// ═══════════════════════════════════════════════════════════════════════════
// The words
// ═══════════════════════════════════════════════════════════════════════════

/// The dialog's title, and the word its save dialogs use.
pub const TITLE: &str = "Export";

/// How many job file names the dialog lists before it counts the rest.
pub const JOBS_SHOWN: usize = 6;

/// The words of a count, in English: one thing is singular.
fn counted(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// The button of the layers' own export settings: "Export 5 layers".
pub fn layers_label(n: usize) -> String {
    format!("Export {}", counted(n, "layer", "layers"))
}

// ═══════════════════════════════════════════════════════════════════════════
// The presets
// ═══════════════════════════════════════════════════════════════════════════

/// One one-off preset: the size and the format a file is exported at.
///
/// figcraft's `presets` array, in its order: the three PNG scales, the JPG and
/// WebP at 2x, and SVG, PDF and Android Vector Drawable at 1x, where the size
/// means nothing because their output is vector.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportPreset {
    /// The size the export is made at.
    pub size: ExportSize,
    /// The file format.
    pub format: ExportFormat,
}

impl ExportPreset {
    /// Every preset, in the order the dialog lists them.
    pub const ALL: [Self; 8] = [
        Self {
            size: ExportSize::Scale { value: 1.0 },
            format: ExportFormat::Png,
        },
        Self {
            size: ExportSize::Scale { value: 2.0 },
            format: ExportFormat::Png,
        },
        Self {
            size: ExportSize::Scale { value: 3.0 },
            format: ExportFormat::Png,
        },
        Self {
            size: ExportSize::Scale { value: 2.0 },
            format: ExportFormat::Jpg,
        },
        Self {
            size: ExportSize::Scale { value: 2.0 },
            format: ExportFormat::Webp,
        },
        Self {
            size: ExportSize::Scale { value: 1.0 },
            format: ExportFormat::Svg,
        },
        Self {
            size: ExportSize::Scale { value: 1.0 },
            format: ExportFormat::Pdf,
        },
        Self {
            size: ExportSize::Scale { value: 1.0 },
            format: ExportFormat::VectorDrawable,
        },
    ];

    /// The row's label: "PNG @2x" for an image, the format alone for vector.
    ///
    /// figcraft's rule: a raster format's size changes the pixels, so it is
    /// said; a vector format's does not, so it is not.
    pub fn label(self) -> String {
        if self.format.is_raster() {
            format!("{} @{}", self.format.label(), self.size.label())
        } else {
            self.format.label().to_owned()
        }
    }

    /// What the format's short label does not say, for the row's note.
    ///
    /// figcraft shows it as a hover tip; Spool has no tooltip, so the dialog
    /// draws it under the row. "XML" is an Android Vector Drawable.
    pub fn tip(self) -> Option<&'static str> {
        match self.format {
            ExportFormat::VectorDrawable => Some("Android Vector Drawable"),
            _ => None,
        }
    }

    /// The export setting this preset asks for, with the drafted size, suffix
    /// and print options.
    pub fn setting(self, size: ExportSize, suffix: &str, print: PrintSettings) -> ExportSetting {
        ExportSetting {
            size,
            suffix: suffix.to_owned(),
            format: self.format,
            print,
            ..ExportSetting::default()
        }
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The app project layouts
// ═══════════════════════════════════════════════════════════════════════════

/// One app project layout the dialog can export PNGs into: the `layout`
/// parameter of `file.exportLayers`, its row and the files it writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppLayout {
    /// The engine's `layout` value.
    pub id: &'static str,
    /// The row's label.
    pub label: &'static str,
    /// The files it writes, as the row's note.
    pub files: &'static str,
}

/// The layouts the dialog offers, in figcraft's order.
pub const APP_LAYOUTS: [AppLayout; 3] = [
    AppLayout {
        id: "flutter",
        label: "Flutter: 1x, 2x and 3x",
        files: "name.png, 2.0x/name.png and 3.0x/name.png",
    },
    AppLayout {
        id: "ios",
        label: "iOS image set: 1x, 2x and 3x",
        files: "name.imageset/ with name.png, name@2x.png, name@3x.png and Contents.json",
    },
    AppLayout {
        id: "android",
        label: "Android: mdpi to xxxhdpi",
        files: "drawable-mdpi/ to drawable-xxxhdpi/, at 1x, 1.5x, 2x, 3x and 4x",
    },
];

// ═══════════════════════════════════════════════════════════════════════════
// The model
// ═══════════════════════════════════════════════════════════════════════════

/// One file an export with the layers' own settings would write.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportJobRow {
    /// The layer it exports.
    pub id: NodeId,
    /// The file name, unique among the jobs.
    pub file: String,
    /// The setting it uses.
    pub setting: ExportSetting,
}

impl From<ExportJob> for ExportJobRow {
    fn from(job: ExportJob) -> Self {
        Self {
            id: job.id,
            file: job.file,
            setting: job.setting,
        }
    }
}

/// The Export dialog, as data.
///
/// Built from a document and the selection; every field is something the
/// dialog draws, and every command builder reads the fields rather than the
/// document again, so what a click exports is what the dialog showed.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportDialogModel {
    /// The document's name, for the whole-file exports.
    pub name: String,
    /// The layers the one-off exports write: the selection, or the page's
    /// top-level layers when nothing is selected.
    pub ids: Vec<NodeId>,
    /// The layers the settings export lists: the selection, or every layer on
    /// the page that has export settings when nothing is selected.
    pub with_settings: Vec<NodeId>,
    /// The files an export with the layers' own settings would write.
    pub jobs: Vec<ExportJobRow>,
    /// The one-off presets, in figcraft's order: every format, at the size it
    /// means something at.
    pub presets: Vec<ExportPreset>,
    /// Which preset the size and suffix drafts edit.
    pub selected: usize,
    /// The size being drafted, as typed: "2x", "512w", "512h".
    pub size: String,
    /// The suffix being drafted, after the layer's name.
    pub suffix: String,
    /// The file name a one-off export of the first layer would write.
    pub preview: String,
    /// The PDF print options a one-off PDF export uses.
    pub print: PrintSettings,
    /// Whether the document is a board, so it also exports as `.jam`.
    pub board: bool,
    /// Whether the page has animation, so its timeline can be exported.
    pub animated: bool,
}

impl ExportDialogModel {
    /// The model of a document, its page and a selection.
    ///
    /// With nothing selected, the dialog speaks for the page: its top-level
    /// layers are what a one-off export writes, and every layer on it with
    /// export settings is what the settings export writes.
    pub fn from_document(doc: &Document, page: NodeId, selection: &[NodeId]) -> Self {
        let ids = if selection.is_empty() {
            doc.node(page)
                .map(|p| p.children.clone())
                .unwrap_or_default()
        } else {
            selection.to_vec()
        };
        let with_settings = if selection.is_empty() {
            exportable_layers(doc, page)
        } else {
            selection.to_vec()
        };
        let jobs = export_jobs(doc, &with_settings)
            .into_iter()
            .map(ExportJobRow::from)
            .collect();
        let first = ExportPreset::ALL[0];
        let mut model = Self {
            name: doc.name.clone(),
            ids,
            with_settings,
            jobs,
            presets: ExportPreset::ALL.to_vec(),
            selected: 0,
            size: first.size.label(),
            suffix: String::new(),
            preview: String::new(),
            print: PrintSettings::default(),
            board: is_board(doc),
            animated: !figcraft_doc::anim::motion::animated_nodes(doc, page).is_empty(),
        };
        model.refresh_preview(doc);
        model
    }

    /// The model of a session: its document, its page and its selection.
    pub fn of(session: &Session) -> Option<Self> {
        let ds = session.ds().ok()?;
        let doc: &Document = &ds.doc;
        Some(Self::from_document(doc, ds.page, &session.selection()))
    }

    /// The preset the drafts edit, if the list has one.
    pub fn preset(&self) -> Option<ExportPreset> {
        self.presets.get(self.selected).copied()
    }

    /// Every format the presets cover, in the engine's order.
    ///
    /// The dialog lists the formats as preset rows rather than as a dropdown,
    /// so this is derived from them: one entry per format, no duplicates.
    pub fn formats(&self) -> Vec<ExportFormat> {
        let mut out = Vec::new();
        for preset in &self.presets {
            if !out.contains(&preset.format) {
                out.push(preset.format);
            }
        }
        out
    }

    /// Pick a preset: its size becomes the size draft and the suffix starts
    /// over, because the old suffix was written for the old format.
    pub fn select_preset(&mut self, k: usize) {
        if let Some(preset) = self.presets.get(k).copied() {
            self.selected = k;
            self.size = preset.size.label();
            self.suffix.clear();
        }
    }

    /// The size the draft parses to, when the engine would accept it.
    pub fn drafted_size(&self) -> Option<ExportSize> {
        ExportSize::parse(&self.size)
    }

    /// The setting the selected preset and the drafts ask for, when the size
    /// is one the engine accepts.
    pub fn setting(&self) -> Option<ExportSetting> {
        let preset = self.preset()?;
        let size = self.drafted_size()?;
        Some(preset.setting(size, &self.suffix, self.print))
    }

    /// Recompute [`Self::preview`] from the first layer's name, the drafted
    /// suffix and the format's extension.
    ///
    /// figcraft's suggested name, word for word: the first layer's name (or
    /// "Export"), the setting's file suffix - the typed one, else "@2x" for a
    /// raster scale that is not 1 - and the extension.
    pub fn refresh_preview(&mut self, doc: &Document) {
        self.preview = match self.setting() {
            Some(setting) => suggested_name(doc, &self.ids, &setting, TITLE),
            None => TITLE.to_owned(),
        };
    }

    /// How many layers the settings export writes (jobs can repeat a layer).
    pub fn job_layers(&self) -> usize {
        let mut ids: Vec<NodeId> = self.jobs.iter().map(|job| job.id).collect();
        ids.sort_unstable_by_key(|id| id.0);
        ids.dedup();
        ids.len()
    }

    /// The command that exports the layers with their own settings, when
    /// there is anything to export.
    pub fn layers_request(&self) -> Option<ExportRequest> {
        if self.jobs.is_empty() {
            return None;
        }
        Some(ExportRequest {
            command: "file.exportLayers",
            params: json!({ "ids": self.with_settings }),
            suggested: self.name.clone(),
            writes: ExportWrites::Folder,
            extension: None,
        })
    }

    /// The command that exports `ids` as one file with the drafted setting.
    pub fn one_file_request(&self) -> Option<ExportRequest> {
        if self.ids.is_empty() {
            return None;
        }
        let setting = self.setting()?;
        let mut params = setting_params(&setting);
        params["ids"] = json!(self.ids);
        Some(ExportRequest {
            command: "file.export",
            params,
            suggested: self.preview.clone(),
            writes: ExportWrites::OneFile,
            extension: Some(setting.format.ext()),
        })
    }

    /// The command that exports `ids` as PNGs in an app project's folders.
    pub fn layout_request(&self, layout: &'static str) -> Option<ExportRequest> {
        if self.ids.is_empty() {
            return None;
        }
        Some(ExportRequest {
            command: "file.exportLayers",
            params: json!({ "ids": self.ids, "layout": layout }),
            suggested: self.name.clone(),
            writes: ExportWrites::Folder,
            extension: None,
        })
    }

    /// The command that exports the whole file as `format` ("fig", or "jam"
    /// for a board).
    pub fn whole_file_request(&self, format: &'static str) -> ExportRequest {
        ExportRequest {
            command: "file.export",
            params: json!({ "format": format }),
            suggested: format!("{}.{format}", self.name),
            writes: ExportWrites::OneFile,
            extension: Some(format),
        }
    }

    /// The command that exports the page's motion timeline as `format`
    /// ("json", or "webm" for the video).
    pub fn motion_request(&self, format: &'static str) -> ExportRequest {
        ExportRequest {
            command: "motion.export",
            params: json!({ "format": format }),
            suggested: format!("{}.{format}", self.name),
            writes: ExportWrites::OneFile,
            extension: Some(format),
        }
    }

    /// The print options as `export.update` and `file.export` spell them.
    pub fn print_params(&self) -> Value {
        print_params(&self.print)
    }
}

/// The file name a one-off export of `ids` suggests: the first layer's name
/// (or `fallback`) with the setting's suffix and extension.
pub fn suggested_name(
    doc: &Document,
    ids: &[NodeId],
    setting: &ExportSetting,
    fallback: &str,
) -> String {
    let name = ids
        .first()
        .and_then(|id| doc.node(*id))
        .map_or(fallback, |n| n.name.as_str());
    format!("{name}{}.{}", setting.file_suffix(), setting.format.ext())
}

/// A setting as `file.export` parameters: its size, format and options, and a
/// PDF's print options instead of its `print` struct.
///
/// The suffix is left out: the suggested file name already carries it, and a
/// path the host picks decides the name anyway.
/// The page's "Export page as PNG" (`export_panel::page_section`): every top-level layer of
/// `page` as one PNG with the default setting, named after the page.
pub fn page_png_request(doc: &Document, page: NodeId) -> Option<ExportRequest> {
    let node = doc.node(page)?;
    let setting = ExportSetting::default();
    let mut params = setting_params(&setting);
    params["ids"] = json!(node.children);
    Some(ExportRequest {
        command: "file.export",
        params,
        suggested: format!("{}.{}", node.name, setting.format.ext()),
        writes: ExportWrites::OneFile,
        extension: Some(setting.format.ext()),
    })
}

pub fn setting_params(setting: &ExportSetting) -> Value {
    let mut params = serde_json::to_value(setting).unwrap_or_else(|_| json!({}));
    if let Value::Object(map) = &mut params {
        map.remove("print");
        map.remove("suffix");
        if setting.format == ExportFormat::Pdf {
            if let Value::Object(print) = print_params(&setting.print) {
                map.extend(print);
            }
        }
    }
    params
}

/// Print options as command parameters: `bleed`, `cropMarks`, `bleedMarks`,
/// `cmyk` and `outputIntent`.
pub fn print_params(print: &PrintSettings) -> Value {
    json!({
        "bleed": print.bleed(),
        "cropMarks": print.crop_marks,
        "bleedMarks": print.bleed_marks,
        "cmyk": print.cmyk,
        "outputIntent": print.writes_output_intent(),
    })
}

// ═══════════════════════════════════════════════════════════════════════════
// The requests
// ═══════════════════════════════════════════════════════════════════════════

/// What an export writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportWrites {
    /// One file, through a save dialog.
    OneFile,
    /// Many files, into a folder.
    Folder,
}

/// One export the dialog asks for: the engine command, its parameters, and
/// what the host must pick for it.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportRequest {
    /// The engine command id.
    pub command: &'static str,
    /// Its parameters, without the path.
    pub params: Value,
    /// The file or folder name the dialog suggests.
    pub suggested: String,
    /// Whether this writes one file or a folder of them.
    pub writes: ExportWrites,
    /// The extension of a one-file export, for the save dialog's filter.
    pub extension: Option<&'static str>,
}

impl ExportRequest {
    /// The command parameters with the path the user picked: `path` for one
    /// file, `dir` for a folder.
    pub fn params_for(&self, path: &str) -> Value {
        let mut params = self.params.clone();
        match self.writes {
            ExportWrites::OneFile => params["path"] = json!(path),
            ExportWrites::Folder => params["dir"] = json!(path),
        }
        params
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// The dialog's own state
// ═══════════════════════════════════════════════════════════════════════════

/// Which draft has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportField {
    /// The size of the selected preset.
    Size,
    /// The suffix of the selected preset.
    Suffix,
    /// The bleed of the PDF print options.
    Bleed,
}

impl ExportField {
    /// The focus slot of the field: one handle per field, made once.
    fn slot(self) -> usize {
        match self {
            Self::Size => 0,
            Self::Suffix => 1,
            Self::Bleed => 2,
        }
    }
}

/// One checkbox of the PDF print options.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrintToggle {
    /// Crop marks outside the bleed.
    CropMarks,
    /// Bleed marks outside the bleed.
    BleedMarks,
    /// CMYK colour instead of RGB.
    Cmyk,
    /// With CMYK: the profile as the file's output intent.
    OutputIntent,
}

impl PrintToggle {
    /// The toggles every PDF export offers.
    pub const ALL: [Self; 3] = [Self::CropMarks, Self::BleedMarks, Self::Cmyk];

    /// The row's label, figcraft's word for word.
    pub fn label(self) -> &'static str {
        match self {
            Self::CropMarks => "Crop marks",
            Self::BleedMarks => "Bleed marks",
            Self::Cmyk => "CMYK colour",
            Self::OutputIntent => "Embed CMYK profile",
        }
    }

    /// The debug selector's name for the row.
    pub fn id(self) -> &'static str {
        match self {
            Self::CropMarks => "crop-marks",
            Self::BleedMarks => "bleed-marks",
            Self::Cmyk => "cmyk",
            Self::OutputIntent => "output-intent",
        }
    }

    /// Whether the print settings have it on.
    pub fn value(self, print: &PrintSettings) -> bool {
        match self {
            Self::CropMarks => print.crop_marks,
            Self::BleedMarks => print.bleed_marks,
            Self::Cmyk => print.cmyk,
            Self::OutputIntent => print.output_intent,
        }
    }

    /// Flip it. Turning CMYK off drops its output intent with it, because a
    /// profile of a conversion that is not happening is nothing.
    pub fn flip(self, print: &mut PrintSettings) {
        match self {
            Self::CropMarks => print.crop_marks = !print.crop_marks,
            Self::BleedMarks => print.bleed_marks = !print.bleed_marks,
            Self::Cmyk => {
                print.cmyk = !print.cmyk;
                if !print.cmyk {
                    print.output_intent = false;
                }
            }
            Self::OutputIntent => print.output_intent = !print.output_intent,
        }
    }
}

/// The dialog's presentation state: the model, which draft is open, the
/// bleed being typed, and the keyboard focus of each field, made once.
///
/// Presentation only, never in the document: the print options are a one-off
/// export's, not a layer's setting, so they live here rather than in the model
/// of the document.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportDialogState {
    /// What the dialog shows.
    pub model: ExportDialogModel,
    /// Which draft has the keyboard, if any.
    pub field: Option<ExportField>,
    /// The bleed as typed, before Enter parses it into the print settings.
    pub bleed: String,
    /// Whether the next typed character replaces the draft, as a freshly
    /// opened field's does.
    pub select_all: bool,
    /// The focus handle of each field, made when it is first drawn.
    focus: [Option<FocusHandle>; 3],
}

impl ExportDialogState {
    /// The state a dialog starts in, over a model.
    pub fn new(model: ExportDialogModel) -> Self {
        Self {
            model,
            field: None,
            bleed: String::new(),
            select_all: false,
            focus: [None, None, None],
        }
    }
}

/// The shared state a surface holds for the dialog.
pub type ExportHandle = Rc<RefCell<ExportDialogState>>;

/// What a surface hosting the Export dialog must be able to do.
///
/// The dialog draws and asks; the surface owns the engine and the file
/// dialogs. It never touches the document itself, so the engine's command
/// surface stays the one operation boundary.
pub trait ExportHost: Sized + 'static {
    /// Run one export: pick the file or folder the request names, then
    /// execute its command.
    fn run_export(&mut self, request: ExportRequest, cx: &mut Context<Self>);
    /// Close the dialog.
    fn close_export(&mut self, cx: &mut Context<Self>);
}

/// The keyboard focus of a draft field, made once.
fn field_focus<T: ExportHost>(
    state: &ExportHandle,
    field: ExportField,
    cx: &mut Context<T>,
) -> Option<FocusHandle> {
    let mut state = state.borrow_mut();
    let slot = &mut state.focus[field.slot()];
    if slot.is_none() {
        *slot = Some(cx.focus_handle());
    }
    slot.clone()
}

/// The text a draft field edits.
fn draft_text(state: &mut ExportDialogState, field: ExportField) -> &mut String {
    match field {
        ExportField::Size => &mut state.model.size,
        ExportField::Suffix => &mut state.model.suffix,
        ExportField::Bleed => &mut state.bleed,
    }
}

/// What one key does to the open draft.
///
/// The grammar is the Inspector's, kept small: characters append (the first
/// replaces the draft when the field was just opened), Backspace deletes,
/// Enter commits - the bleed is parsed here, a size or suffix is already in
/// the model - and Escape drops what was typed.
fn draft_key<T: ExportHost>(
    state: &ExportHandle,
    field: ExportField,
    key: &str,
    typed: Option<&str>,
    cx: &mut Context<T>,
) {
    {
        let mut state = state.borrow_mut();
        match key {
            "enter" | "escape" => {
                if field == ExportField::Bleed {
                    let text = std::mem::take(&mut state.bleed);
                    if key == "enter" {
                        if let Some(pt) = PrintSettings::parse_length(&text) {
                            state.model.print.bleed = pt.min(PrintSettings::MAX_BLEED);
                        }
                    }
                    state.bleed = PrintSettings::length_label(state.model.print.bleed);
                }
                state.field = None;
            }
            "backspace" => {
                draft_text(&mut state, field).pop();
            }
            _ => {
                if let Some(typed) = typed.filter(|t| t.chars().count() == 1) {
                    if state.select_all {
                        draft_text(&mut state, field).clear();
                        state.select_all = false;
                    }
                    draft_text(&mut state, field).push_str(typed);
                }
            }
        }
    }
    cx.notify();
}

/// The character a key produced, when it is text and not a chord.
///
/// The platform says which character it was; a key that is one character and
/// carries none is that character, because the named keys all have longer
/// names.
fn typed_char(event: &gpui::KeyDownEvent) -> Option<String> {
    if event.keystroke.modifiers.control || event.keystroke.modifiers.platform {
        return None;
    }
    event.keystroke.key_char.clone().or_else(|| {
        let key = event.keystroke.key.as_str();
        if key.chars().count() == 1 {
            Some(key.to_owned())
        } else {
            None
        }
    })
}

// ═══════════════════════════════════════════════════════════════════════════
// The dialog
// ═══════════════════════════════════════════════════════════════════════════

/// One line of small text under a group of rows.
fn caption(text: String) -> Div {
    div()
        .px(px(10.0))
        .py(px(2.0))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .child(text)
}

/// A muted line under a control.
fn note(text: &str) -> Div {
    div()
        .px(px(10.0))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_tertiary))
        .child(text.to_owned())
}

/// A hairline between groups.
fn divider() -> Div {
    div()
        .my(px(6.0))
        .h(px(1.0))
        .w_full()
        .bg(rgb(theme::tokens_now().border))
}

/// One row of a list: its label, and its note when it has one.
fn choice_row<T: ExportHost>(
    id: String,
    label: String,
    tip: Option<&'static str>,
    selected: bool,
    enabled: bool,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let debug = id.clone();
    let mut row = div()
        .id(SharedString::from(id))
        .debug_selector(move || debug.clone())
        .flex()
        .flex_col()
        .gap(px(1.0))
        .px(px(10.0))
        .py(px(5.0))
        .rounded_md()
        .text_xs()
        .text_color(rgb(if enabled {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_tertiary
        }))
        .child(label);
    if let Some(tip) = tip {
        row = row.child(
            div()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(tip.to_owned()),
        );
    }
    if selected {
        row = row.bg(rgb(theme::tokens_now().selected_row));
    }
    if enabled {
        row = row
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |host, _, _, cx| on_click(host, cx)));
    }
    row
}

/// A full-width outlined button; `enabled` decides whether it clicks.
fn wide_button<T: ExportHost>(
    id: &'static str,
    label: String,
    enabled: bool,
    on_click: impl Fn(&mut T, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let mut button = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex()
        .items_center()
        .justify_center()
        .mx(px(10.0))
        .my(px(2.0))
        .h(px(24.0))
        .rounded_md()
        .border_1()
        .border_color(rgb(theme::tokens_now().border))
        .text_xs()
        .text_color(rgb(if enabled {
            theme::tokens_now().text
        } else {
            theme::tokens_now().text_tertiary
        }))
        .child(label);
    if enabled {
        button = button
            .cursor_pointer()
            .hover(|style| style.bg(rgb(theme::tokens_now().hover)))
            .on_click(cx.listener(move |host, _, _, cx| on_click(host, cx)));
    }
    button
}

/// One draft field: its label, its text (with a caret while it is open), and
/// the keys it takes.
fn draft_field<T: ExportHost>(
    id: &'static str,
    label: &'static str,
    value: String,
    field: ExportField,
    state: &ExportHandle,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let focus = field_focus(state, field, cx);
    let editing = state.borrow().field == Some(field);
    let shared = Rc::clone(state);
    let mut el = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .flex()
        .flex_1()
        .items_center()
        .justify_between()
        .gap_2()
        .px(px(8.0))
        .py(px(4.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(if editing {
            theme::tokens_now().accent
        } else {
            theme::BORDER_SOFT
        }))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_text()
        .child(
            div()
                .text_color(rgb(theme::tokens_now().text_tertiary))
                .child(label),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}-value")))
                .debug_selector(move || format!("{id}-value"))
                .child(value),
        );
    if let Some(focus) = focus {
        el = el.track_focus(&focus);
        el = el.on_key_down(
            cx.listener(move |_host, event: &gpui::KeyDownEvent, _window, cx| {
                let key = event.keystroke.key.as_str();
                let typed = typed_char(event);
                draft_key(&shared, field, key, typed.as_deref(), cx);
            }),
        );
    }
    let shared = Rc::clone(state);
    el.on_click(cx.listener(move |_host, _, _, cx| {
        {
            let mut state = shared.borrow_mut();
            state.field = Some(field);
            state.select_all = true;
            if field == ExportField::Bleed {
                state.bleed = PrintSettings::length_label(state.model.print.bleed);
            }
        }
        cx.notify();
    }))
}

/// One checkbox of the print options.
fn print_toggle_row<T: ExportHost>(
    toggle: PrintToggle,
    print: &PrintSettings,
    state: &ExportHandle,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let on = toggle.value(print);
    let id = format!("export-print-{}", toggle.id());
    let debug = id.clone();
    let shared = Rc::clone(state);
    div()
        .id(SharedString::from(id))
        .debug_selector(move || debug.clone())
        .flex()
        .items_center()
        .gap_2()
        .px(px(10.0))
        .py(px(3.0))
        .text_xs()
        .text_color(rgb(theme::tokens_now().text_secondary))
        .cursor_pointer()
        .child(if on { "☑" } else { "☐" })
        .child(toggle.label())
        .on_click(cx.listener(move |_host, _, _, cx| {
            toggle.flip(&mut shared.borrow_mut().model.print);
            cx.notify();
        }))
}

/// The Export dialog: the layers' own export settings, the one-off presets
/// with their size, suffix and preview, the PDF print options, the app project
/// layouts, the page's animation and the whole file.
pub fn export_dialog<T: ExportHost>(
    state: &ExportHandle,
    session: &Rc<RefCell<Session>>,
    cx: &mut Context<T>,
) -> AnyElement {
    // The preview name follows the drafts and the layers' names.
    if let Ok(doc) = session.borrow().doc() {
        state.borrow_mut().model.refresh_preview(doc);
    }
    let (model, editing, bleed) = {
        let state = state.borrow();
        (state.model.clone(), state.field, state.bleed.clone())
    };
    let bleed_text = match editing {
        Some(ExportField::Bleed) => bleed,
        _ => PrintSettings::length_label(model.print.bleed),
    };
    let shown = |field: ExportField, value: &str| match editing {
        Some(open) if open == field => format!("{value}|"),
        _ => value.to_owned(),
    };

    let mut card = div()
        .id("export-dialog")
        .debug_selector(|| "export-dialog".to_owned())
        .absolute()
        .left(px(320.0))
        .top(px(90.0))
        .w(px(320.0))
        .flex()
        .flex_col()
        .gap_1()
        .p(px(10.0))
        .rounded_md()
        .bg(rgb(theme::tokens_now().bg))
        .border_1()
        .border_color(rgb(theme::tokens_now().border));

    // ── The header ─────────────────────────────────────────────────────────
    card = card.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(10.0))
            .child(
                div()
                    .text_xs()
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(rgb(theme::tokens_now().text))
                    .child(TITLE),
            )
            .child(
                div()
                    .id("export-close")
                    .debug_selector(|| "export-close".to_owned())
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .cursor_pointer()
                    .hover(|style| style.text_color(rgb(theme::tokens_now().text)))
                    .child("×")
                    .on_click(cx.listener(|host, _, _, cx| host.close_export(cx))),
            ),
    );

    // ── The layers' own export settings ────────────────────────────────────
    if !model.jobs.is_empty() {
        card = card.child(caption("With the layers' export settings".to_owned()));
        for job in model.jobs.iter().take(JOBS_SHOWN) {
            card = card.child(
                div()
                    .px(px(10.0))
                    .text_xs()
                    .text_color(rgb(theme::tokens_now().text))
                    .child(job.file.clone()),
            );
        }
        if model.jobs.len() > JOBS_SHOWN {
            card = card.child(caption(format!(
                "and {} more",
                model.jobs.len() - JOBS_SHOWN
            )));
        }
        let export_layers = {
            let state = Rc::clone(state);
            move |host: &mut T, cx: &mut Context<T>| {
                if let Some(request) = state.borrow().model.layers_request() {
                    host.run_export(request, cx);
                }
            }
        };
        card = card.child(wide_button(
            "export-layers",
            layers_label(model.job_layers()),
            true,
            export_layers,
            cx,
        ));
        card = card.child(divider());
    }

    // ── One file with a preset ─────────────────────────────────────────────
    card = card.child(caption(counted(
        model.ids.len(),
        "layer as one file",
        "layers as one file",
    )));
    for (k, preset) in model.presets.iter().enumerate() {
        let pick = {
            let state = Rc::clone(state);
            move |_: &mut T, cx: &mut Context<T>| {
                state.borrow_mut().model.select_preset(k);
                cx.notify();
            }
        };
        card = card.child(choice_row(
            format!("export-preset-{k}"),
            preset.label(),
            preset.tip(),
            k == model.selected,
            true,
            pick,
            cx,
        ));
    }
    card = card.child(
        div()
            .flex()
            .gap_2()
            .px(px(10.0))
            .child(draft_field(
                "export-size-field",
                "Size",
                shown(ExportField::Size, &model.size),
                ExportField::Size,
                state,
                cx,
            ))
            .child(draft_field(
                "export-suffix-field",
                "Suffix",
                shown(ExportField::Suffix, &model.suffix),
                ExportField::Suffix,
                state,
                cx,
            )),
    );
    card = card.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .px(px(10.0))
            .text_xs()
            .child(
                div()
                    .text_color(rgb(theme::tokens_now().text_tertiary))
                    .child("Preview"),
            )
            .child(
                div()
                    .id("export-preview")
                    .debug_selector(|| "export-preview".to_owned())
                    .text_color(rgb(theme::tokens_now().text))
                    .child(model.preview.clone()),
            ),
    );
    if model.ids.is_empty() {
        card = card.child(note("Nothing to export"));
    } else if model.drafted_size().is_none() {
        card = card.child(note("Size: 2x, 512w or 512h"));
    } else {
        let export_one = {
            let state = Rc::clone(state);
            move |host: &mut T, cx: &mut Context<T>| {
                if let Some(request) = state.borrow().model.one_file_request() {
                    host.run_export(request, cx);
                }
            }
        };
        card = card.child(wide_button(
            "export-one",
            TITLE.to_owned(),
            true,
            export_one,
            cx,
        ));
    }

    // ── The PDF print options ─────────────────────────────────────────────
    card = card.child(caption("PDF print options".to_owned()));
    card = card.child(div().flex().gap_2().px(px(10.0)).child(draft_field(
        "export-bleed-field",
        "Bleed",
        shown(ExportField::Bleed, &bleed_text),
        ExportField::Bleed,
        state,
        cx,
    )));
    for toggle in PrintToggle::ALL {
        card = card.child(print_toggle_row(toggle, &model.print, state, cx));
    }
    if model.print.cmyk {
        card = card.child(print_toggle_row(
            PrintToggle::OutputIntent,
            &model.print,
            state,
            cx,
        ));
    }
    if model.print.bleed_marks && model.print.bleed() <= 0.0 {
        card = card.child(note("Bleed marks need a bleed"));
    }

    // ── App project layouts ────────────────────────────────────────────────
    card = card.child(divider());
    card = card.child(caption(counted(
        model.ids.len(),
        "layer as PNGs in an app project's folders",
        "layers as PNGs in an app project's folders",
    )));
    for layout in APP_LAYOUTS {
        let enabled = !model.ids.is_empty();
        let on_click = {
            let state = Rc::clone(state);
            move |host: &mut T, cx: &mut Context<T>| {
                if let Some(request) = state.borrow().model.layout_request(layout.id) {
                    host.run_export(request, cx);
                }
            }
        };
        card = card.child(choice_row(
            format!("export-layout-{}", layout.id),
            layout.label.to_owned(),
            Some(layout.files),
            false,
            enabled,
            on_click,
            cx,
        ));
    }

    // ── The page's animation ───────────────────────────────────────────────
    if model.animated {
        card = card.child(divider());
        card = card.child(caption("This page's animation".to_owned()));
        for (format, label, tip) in [
            (
                "json",
                "Motion timeline as JSON",
                "Every animated layer's keyframes, easing and clips, for developers",
            ),
            (
                "webm",
                "Motion timeline as WebM video",
                "Every frame of the timeline at its frame rate, as a WebM video",
            ),
        ] {
            let on_click = {
                let state = Rc::clone(state);
                move |host: &mut T, cx: &mut Context<T>| {
                    host.run_export(state.borrow().model.motion_request(format), cx);
                }
            };
            card = card.child(choice_row(
                format!("export-motion-{format}"),
                label.to_owned(),
                Some(tip),
                false,
                true,
                on_click,
                cx,
            ));
        }
    }

    // ── The whole file ─────────────────────────────────────────────────────
    card = card.child(divider());
    card = card.child(caption("The whole file".to_owned()));
    for format in if model.board {
        &["fig", "jam"][..]
    } else {
        &["fig"][..]
    } {
        let label = format!(".{format} (experimental)");
        let on_click = {
            let state = Rc::clone(state);
            let format: &'static str = match *format {
                "jam" => "jam",
                _ => "fig",
            };
            move |host: &mut T, cx: &mut Context<T>| {
                host.run_export(state.borrow().model.whole_file_request(format), cx);
            }
        };
        card = card.child(choice_row(
            format!("export-whole-{format}"),
            label,
            None,
            false,
            true,
            on_click,
            cx,
        ));
    }
    card = card.child(caption(if model.board {
        "Other apps may not open every .jam file exported here.".to_owned()
    } else {
        "Other apps may not open every .fig file exported here.".to_owned()
    }));
    card.into_any_element()
}

#[cfg(test)]
#[path = "dialog_export_tests.rs"]
mod tests;
