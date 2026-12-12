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

use figcraft_doc::{Document, ExportFormat, ExportSetting, ExportSize, NodeId, PrintSettings};
use figcraft_engine::board::is_board;
use figcraft_engine::cmd::file::{export_jobs, exportable_layers, ExportJob};
use figcraft_engine::Session;
use serde_json::{json, Value};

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
