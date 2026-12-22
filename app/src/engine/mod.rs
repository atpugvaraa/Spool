//! The GPUI frontend, built on the vendored figcraft engine.
//!
//! This module tree is the replacement for Spool's original editor runtime. The
//! old implementation spread across `canvas.rs` (16k lines), `visual.rs`,
//! `document_runtime_bridge.rs`, `hierarchy.rs` and `snap.rs`, and implemented
//! geometry, hit-testing, snapping, gestures and painting by hand against a
//! private runtime model.
//!
//! Everything here delegates to the engine instead:
//!
//! ```text
//!   GPUI  ──pointer/keys──>  figcraft_engine::Session::pointer / ::execute
//!                                │
//!                                ├─ figcraft_doc::Document      (the model)
//!                                ├─ figcraft_layout             (auto-layout)
//!                                ├─ figcraft_text               (shaping, layout)
//!                                ├─ figcraft_pathops            (booleans, strokes)
//!                                └─ figcraft_render::Retained   (pixels)
//!                                                 │
//!                                                 └─> GPUI texture + overlays
//! ```
//!
//! The consequence worth stating: **nothing in this tree mutates the document
//! directly.** Every edit is a command id executed through `Session::execute`,
//! which is what keeps the UI, the CLI, the MCP server and a future agent on one
//! operation surface.
//!
//! ## Why a new tree rather than an in-place rewrite
//!
//! The old files are large, heavily tested, and still green. Editing them in
//! place would make every porting mistake indistinguishable from an intended
//! behaviour change. Building beside them keeps the old path runnable until the
//! swap, and makes the swap one reviewable step.
//!
//! ## Ported from egui
//!
//! figcraft's frontend cannot be reused as code — only as specification. What
//! was reusable outright is the engine side: the menu catalog (`catalog::MENU`),
//! the keymap (`keymap::KEYS`) and the command registry are plain data with no
//! egui in them, and are read at runtime rather than copied.
//!
//! ## Two traps in the keymap port
//!
//! GPUI's `Keystroke::unparse` spells the platform modifier `cmd-` / `super-` /
//! `win-`, while figcraft's bindings are always `cmd-*`. Unnormalised, every
//! shortcut would silently fail to match off macOS.
//!
//! GPUI's keystroke parser reads an upper-case single character as Shift+key,
//! so emitting figcraft's `Cmd+K` verbatim would add Shift to every letter
//! shortcut. Both are handled, and both are pinned by tests over the whole table.

pub mod bidi;
pub mod canvas;
pub mod channel;
pub mod cjk;
pub mod clock;
pub mod control;
pub mod control_server;
pub mod dialog_batch_rename;
pub mod dialog_branch;
pub mod dialog_check_designs;
pub mod dialog_color_profile;
pub mod dialog_credits;
pub mod dialog_export;
pub mod dialog_find;
pub mod dialog_import_report;
pub mod dialog_menu_input;
pub mod dialog_missing_fonts;
pub mod dialog_preferences;
pub mod dialog_sampled_color;
pub mod dialog_updates;
pub mod dialog_variables;
pub mod dialog_version_compare;
pub mod dialogs;
pub mod framework;
pub mod home;
pub mod home_projects;
pub mod home_recents;
pub mod i18n;
pub mod icons;
pub mod inspector_model;
pub mod keymap;
pub mod layers;
#[cfg(test)]
mod layers_focus_tests;
pub mod menus;
pub mod motion;
pub mod notices;
pub mod packed;
pub mod palette;
pub mod panel_a11y;
pub mod panel_arrange;
pub mod panel_assets;
pub mod panel_colorpicker;
pub mod panel_comments;
pub mod panel_components;
pub mod panel_design_map;
pub mod panel_dev_compare;
pub mod panel_devmode;
pub mod panel_effects;
pub mod panel_export;
pub mod panel_frame_presets;
pub mod panel_icons;
pub mod panel_list_drag;
pub mod panel_markdown;
pub mod panel_menu;
pub mod panel_mind_outline;
pub mod panel_paints;
pub mod panel_proto_editor;
pub mod panel_proto_media;
pub mod panel_prototyping;
pub mod panel_scale;
pub mod panel_section;
pub mod panel_selection_colors;
pub mod panel_shortcuts;
pub mod panel_stroke;
pub mod panel_styles;
pub mod panel_typography;
pub mod panel_usage_chart;
pub mod panel_variables;
pub mod panel_vector;
pub mod panel_versions;
pub mod pending_open;
pub mod present;
pub mod present_actions;
pub mod present_chrome;
pub mod present_detail;
pub mod present_draw;
pub mod present_input;
pub mod present_layout;
pub mod present_media;
pub mod present_navigate;
pub mod present_player;
pub mod present_scroll;
pub mod present_transition;
pub mod source_edits;
pub mod state;
pub mod tabs;
pub mod timer_music;
pub mod toolbar;
pub mod typography_axes;
pub mod typography_fields;
pub mod typography_glyphs;
pub mod typography_picker;
pub mod typography_spacing;
pub mod ui;
pub mod ui_scale;
pub mod widget_board_picker;
pub mod widget_combo_menu;
pub mod widget_field_math;
pub mod widget_field_wheel;
pub mod widget_font_preview;
pub mod widget_popover;
pub mod widget_property_rows;
pub mod widget_video_fill;
