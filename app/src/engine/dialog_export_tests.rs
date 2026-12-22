//! Tests of the Export dialog: the model's presets, jobs, preview and command
//! parameters, and the dialog itself drawn in a window.
//!
//! Every fixture goes through the engine's commands, so what a test exports is
//! what a user's document would export.

use super::*;

use gpui::{point, size, Entity, Render, VisualTestContext};

// ── Fixtures ────────────────────────────────────────────────────────────────

/// A node id from a command's answer.
fn id_of(value: &Value) -> NodeId {
    NodeId(value["id"].as_u64().expect("an id"))
}

/// A named frame at the top of the page.
fn frame(session: &mut Session, name: &str) -> NodeId {
    id_of(
        &session
            .execute(
                "frame.create",
                &json!({ "x": 0, "y": 0, "width": 100, "height": 100, "name": name }),
            )
            .expect("a frame"),
    )
}

/// Give a layer an export setting, as the Inspector's Export section does.
fn add_export(session: &mut Session, id: NodeId, setting: Value) {
    session
        .execute("export.add", &json!({ "ids": [id], "setting": setting }))
        .expect("an export setting");
}

/// The model of a session and a selection.
fn model_of(session: &Session, selection: &[NodeId]) -> ExportDialogModel {
    ExportDialogModel::from_document(
        session.doc().expect("the document"),
        session.page().expect("a page"),
        selection,
    )
}

// ── The presets and the formats ──────────────────────────────────────────────

#[test]
fn presets_are_every_format_at_the_size_it_means_something_at() {
    let session = Session::new();
    let model = model_of(&session, &[]);

    let listed: Vec<(ExportFormat, ExportSize)> =
        model.presets.iter().map(|p| (p.format, p.size)).collect();
    assert_eq!(
        listed,
        vec![
            (ExportFormat::Png, ExportSize::Scale { value: 1.0 }),
            (ExportFormat::Png, ExportSize::Scale { value: 2.0 }),
            (ExportFormat::Png, ExportSize::Scale { value: 3.0 }),
            (ExportFormat::Jpg, ExportSize::Scale { value: 2.0 }),
            (ExportFormat::Webp, ExportSize::Scale { value: 2.0 }),
            (ExportFormat::Svg, ExportSize::Scale { value: 1.0 }),
            (ExportFormat::Pdf, ExportSize::Scale { value: 1.0 }),
            (
                ExportFormat::VectorDrawable,
                ExportSize::Scale { value: 1.0 }
            ),
        ],
        "figcraft's presets, in its order"
    );

    let labels: Vec<String> = model.presets.iter().map(|p| p.label()).collect();
    assert_eq!(
        labels,
        vec!["PNG @1x", "PNG @2x", "PNG @3x", "JPG @2x", "WebP @2x", "SVG", "PDF", "XML",],
        "a raster row says its size; a vector row does not"
    );

    assert_eq!(
        model.presets[7].tip(),
        Some("Android Vector Drawable"),
        "XML is an Android Vector Drawable"
    );
    assert!(
        model.presets[..7].iter().all(|p| p.tip().is_none()),
        "only the drawable's short label needs a note"
    );
}

#[test]
fn formats_are_the_presets_formats_without_repeats() {
    let session = Session::new();
    let model = model_of(&session, &[]);
    assert_eq!(
        model.formats(),
        vec![
            ExportFormat::Png,
            ExportFormat::Jpg,
            ExportFormat::Webp,
            ExportFormat::Svg,
            ExportFormat::Pdf,
            ExportFormat::VectorDrawable,
        ]
    );
}

#[test]
fn picking_a_preset_drafts_its_size_and_forgets_the_old_suffix() {
    let session = Session::new();
    let mut model = model_of(&session, &[]);
    assert_eq!(model.selected, 0);
    assert_eq!(model.size, "1x");

    model.suffix = "@draft".to_owned();
    model.select_preset(4);
    assert_eq!(model.selected, 4);
    assert_eq!(model.size, "2x");
    assert!(
        model.suffix.is_empty(),
        "the old suffix was written for the old format"
    );

    model.select_preset(99);
    assert_eq!(
        model.selected, 4,
        "an index the list does not have changes nothing"
    );
}

// ── The jobs and the page fallback ───────────────────────────────────────────

#[test]
fn job_rows_are_the_layers_own_settings() {
    let mut session = Session::new();
    let card = frame(&mut session, "Card");
    let icon = frame(&mut session, "Icon");
    let background = frame(&mut session, "Background");
    add_export(&mut session, card, json!({ "format": "png", "size": "1x" }));
    add_export(
        &mut session,
        card,
        json!({ "format": "jpg", "size": "2x", "suffix": "@2x" }),
    );
    add_export(&mut session, icon, json!({ "format": "svg" }));

    let model = model_of(&session, &[]);
    let files: Vec<&str> = model.jobs.iter().map(|job| job.file.as_str()).collect();
    assert_eq!(files, vec!["Card.png", "Card@2x.jpg", "Icon.svg"]);
    assert_eq!(model.jobs[0].id, card);
    assert_eq!(model.jobs[0].setting.format, ExportFormat::Png);
    assert_eq!(model.job_layers(), 2, "Card's two files are one layer");
    assert_eq!(
        model.with_settings,
        vec![card, icon],
        "the layers with settings, in document order"
    );
    assert_eq!(
        model.ids,
        vec![card, icon, background],
        "with nothing selected, the page's top-level layers are the one-off export"
    );
}

#[test]
fn a_selection_narrows_the_jobs_to_it() {
    let mut session = Session::new();
    let card = frame(&mut session, "Card");
    let icon = frame(&mut session, "Icon");
    add_export(&mut session, card, json!({ "format": "png" }));
    add_export(&mut session, icon, json!({ "format": "svg" }));

    let model = model_of(&session, &[icon]);
    assert_eq!(model.ids, vec![icon]);
    assert_eq!(model.with_settings, vec![icon]);
    assert_eq!(
        model
            .jobs
            .iter()
            .map(|job| job.file.as_str())
            .collect::<Vec<_>>(),
        vec!["Icon.svg"],
        "the settings export is the selection's, not the page's"
    );
}

#[test]
fn nothing_selected_speaks_for_the_page() {
    let mut session = Session::new();
    let first = frame(&mut session, "First");
    let second = frame(&mut session, "Second");
    add_export(&mut session, second, json!({ "format": "png" }));
    session
        .execute("select.none", &json!({}))
        .expect("no selection");

    let model = model_of(&session, &[]);
    assert_eq!(model.ids, vec![first, second]);
    assert_eq!(
        model.with_settings,
        vec![second],
        "only the layer with settings is in the settings export"
    );
    assert_eq!(
        model,
        ExportDialogModel::of(&session).expect("a model"),
        "of() is from_document() over the session's page and selection"
    );
}

// ── The preview name ────────────────────────────────────────────────────────

#[test]
fn the_preview_is_the_first_layers_name_with_suffix_and_extension() {
    let mut session = Session::new();
    frame(&mut session, "Card");
    let doc = session.doc().expect("the document");
    let mut model = model_of(&session, &[]);
    assert_eq!(model.preview, "Card.png");

    model.select_preset(1);
    assert_eq!(
        model.preview, "Card.png",
        "the draft changes the name only when the dialog redraws"
    );
    model.refresh_preview(doc);
    assert_eq!(
        model.preview, "Card@2x.png",
        "a raster scale that is not 1 gets @2x"
    );

    model.suffix = "_final".to_owned();
    model.refresh_preview(doc);
    assert_eq!(model.preview, "Card_final.png", "the typed suffix wins");

    model.select_preset(5);
    model.refresh_preview(doc);
    assert_eq!(model.preview, "Card.svg", "vector has no scale suffix");

    model.size = "0x".to_owned();
    model.refresh_preview(doc);
    assert_eq!(
        model.preview, TITLE,
        "a size the engine refuses has no name"
    );
}

// ── The commands ────────────────────────────────────────────────────────────

#[test]
fn requests_carry_each_commands_params() {
    let mut session = Session::new();
    let card = frame(&mut session, "Card");
    add_export(&mut session, card, json!({ "format": "png" }));
    let model = model_of(&session, &[]);

    let layers = model.layers_request().expect("the settings export");
    assert_eq!(layers.command, "file.exportLayers");
    assert_eq!(layers.params, json!({ "ids": [card] }));
    assert_eq!(layers.suggested, model.name);
    assert_eq!(layers.writes, ExportWrites::Folder);
    assert_eq!(layers.extension, None);

    let one = model.one_file_request().expect("a one file export");
    assert_eq!(one.command, "file.export");
    assert_eq!(one.params["ids"], json!([card]));
    assert_eq!(one.params["format"], json!("png"));
    assert_eq!(one.params["size"], json!({ "by": "scale", "value": 1.0 }));
    assert!(
        one.params.get("suffix").is_none(),
        "the name carries the suffix"
    );
    assert_eq!(one.suggested, "Card.png");
    assert_eq!(one.writes, ExportWrites::OneFile);
    assert_eq!(one.extension, Some("png"));

    let layout = model.layout_request("ios").expect("a layout export");
    assert_eq!(layout.command, "file.exportLayers");
    assert_eq!(layout.params, json!({ "ids": [card], "layout": "ios" }));
    assert_eq!(layout.writes, ExportWrites::Folder);
    assert_eq!(layout.extension, None);

    let whole = model.whole_file_request("fig");
    assert_eq!(whole.command, "file.export");
    assert_eq!(whole.params, json!({ "format": "fig" }));
    assert_eq!(whole.suggested, format!("{}.fig", model.name));
    assert_eq!(whole.extension, Some("fig"));

    let motion = model.motion_request("webm");
    assert_eq!(motion.command, "motion.export");
    assert_eq!(motion.params, json!({ "format": "webm" }));
    assert_eq!(motion.suggested, format!("{}.webm", model.name));
    assert_eq!(motion.writes, ExportWrites::OneFile);
    assert_eq!(motion.extension, Some("webm"));
}

#[test]
fn export_page_as_png_takes_every_top_level_layer_named_after_the_page() {
    let mut session = Session::new();
    let a = frame(&mut session, "A");
    let b = frame(&mut session, "B");
    let page = session.page().expect("a page");
    let doc = session.doc().expect("the document");
    let request = page_png_request(doc, page).expect("a page export");
    assert_eq!(request.command, "file.export");
    assert_eq!(request.params["ids"], json!([a, b]));
    assert_eq!(request.params["format"], json!("png"));
    let name = doc.node(page).expect("the page").name.clone();
    assert_eq!(request.suggested, format!("{name}.png"));
    assert_eq!(request.writes, ExportWrites::OneFile);
    assert_eq!(request.extension, Some("png"));
}

#[test]
fn params_for_adds_the_path_the_host_picked() {
    let mut session = Session::new();
    let card = frame(&mut session, "Card");
    add_export(&mut session, card, json!({ "format": "png" }));
    let model = model_of(&session, &[]);

    let one = model.one_file_request().expect("a one file export");
    assert_eq!(
        one.params_for("/tmp/card.png")["path"],
        json!("/tmp/card.png")
    );

    let folder = model.layers_request().expect("the settings export");
    let params = folder.params_for("/tmp/out");
    assert_eq!(params["dir"], json!("/tmp/out"));
    assert!(
        params.get("path").is_none(),
        "a folder export takes a directory"
    );
}

#[test]
fn print_params_are_the_engines_names() {
    let print = PrintSettings {
        bleed: 9.0,
        crop_marks: true,
        bleed_marks: true,
        cmyk: true,
        output_intent: true,
    };
    assert_eq!(
        print_params(&print),
        json!({
            "bleed": 9.0,
            "cropMarks": true,
            "bleedMarks": true,
            "cmyk": true,
            "outputIntent": true,
        })
    );
    assert_eq!(
        print_params(&PrintSettings::default()),
        json!({
            "bleed": 0.0,
            "cropMarks": false,
            "bleedMarks": false,
            "cmyk": false,
            "outputIntent": false,
        })
    );

    let clamped = PrintSettings {
        bleed: 999.0,
        ..PrintSettings::default()
    };
    assert_eq!(
        print_params(&clamped)["bleed"],
        json!(PrintSettings::MAX_BLEED),
        "the bleed is made safe"
    );
    let intent_without_cmyk = PrintSettings {
        output_intent: true,
        ..PrintSettings::default()
    };
    assert_eq!(
        print_params(&intent_without_cmyk)["outputIntent"],
        json!(false),
        "no conversion, no output intent"
    );
}

#[test]
fn pdf_settings_carry_the_print_options_instead_of_a_print_struct() {
    let mut session = Session::new();
    frame(&mut session, "Card");
    let mut model = model_of(&session, &[]);
    model.select_preset(6);
    assert_eq!(model.preset().expect("a preset").format, ExportFormat::Pdf);
    model.print = PrintSettings {
        bleed: 9.0,
        crop_marks: true,
        cmyk: true,
        output_intent: true,
        ..PrintSettings::default()
    };

    let request = model.one_file_request().expect("a PDF export");
    assert_eq!(request.extension, Some("pdf"));
    assert_eq!(request.params["bleed"], json!(9.0));
    assert_eq!(request.params["cropMarks"], json!(true));
    assert_eq!(request.params["cmyk"], json!(true));
    assert_eq!(request.params["outputIntent"], json!(true));
    assert!(
        request.params.get("print").is_none(),
        "the print struct is spelled out"
    );
    assert!(request.params.get("suffix").is_none());

    model.select_preset(0);
    let png = model.one_file_request().expect("a PNG export");
    assert!(
        png.params.get("bleed").is_none(),
        "print options are a PDF's"
    );
}

// ── The edges ──────────────────────────────────────────────────────────────

#[test]
fn an_unparseable_size_has_no_setting_or_preview() {
    let mut session = Session::new();
    frame(&mut session, "Card");
    let doc = session.doc().expect("the document");
    let mut model = model_of(&session, &[]);
    for size in ["0x", "nope", "999999w", ""] {
        model.size = size.to_owned();
        assert!(
            model.drafted_size().is_none(),
            "{size:?} is not a size the engine accepts"
        );
        assert!(model.setting().is_none());
        assert!(model.one_file_request().is_none());
        model.refresh_preview(doc);
        assert_eq!(model.preview, TITLE);
    }

    model.size = "512h".to_owned();
    assert_eq!(
        model.drafted_size(),
        Some(ExportSize::Height { value: 512.0 })
    );
    assert!(model.setting().is_some());
}

#[test]
fn an_empty_page_has_nothing_to_export() {
    let session = Session::new();
    let model = model_of(&session, &[]);
    assert!(model.ids.is_empty());
    assert!(model.with_settings.is_empty());
    assert!(model.jobs.is_empty());
    assert!(model.layers_request().is_none());
    assert!(model.one_file_request().is_none());
    assert!(model.layout_request("flutter").is_none());
    assert_eq!(
        model.preview, "Export.png",
        "the fallback name and the format's extension"
    );
    assert!(!model.board);
    assert!(!model.animated);
}

#[test]
fn a_board_also_exports_as_jam() {
    let mut session = Session::new();
    session
        .execute("file.newBoard", &json!({}))
        .expect("a board");
    let model = model_of(&session, &[]);
    assert!(model.board);

    let jam = model.whole_file_request("jam");
    assert_eq!(jam.command, "file.export");
    assert_eq!(jam.params, json!({ "format": "jam" }));
    assert_eq!(jam.suggested, format!("{}.jam", model.name));
    assert_eq!(jam.extension, Some("jam"));

    let mut design = Session::new();
    design
        .execute("file.new", &json!({ "name": "Design" }))
        .expect("a design file");
    assert!(!model_of(&design, &[]).board, "a design file has no .jam");
}

#[test]
fn cmyk_off_drops_the_output_intent() {
    let mut print = PrintSettings {
        cmyk: true,
        output_intent: true,
        ..PrintSettings::default()
    };
    PrintToggle::OutputIntent.flip(&mut print);
    assert!(!print.output_intent);

    print.output_intent = true;
    PrintToggle::Cmyk.flip(&mut print);
    assert!(!print.cmyk);
    assert!(
        !print.output_intent,
        "a profile of a conversion that is not happening is nothing"
    );

    PrintToggle::CropMarks.flip(&mut print);
    PrintToggle::BleedMarks.flip(&mut print);
    assert!(print.crop_marks && print.bleed_marks);
}

#[test]
fn print_toggles_have_labels_and_selectors() {
    assert_eq!(
        PrintToggle::ALL.map(|toggle| toggle.id()),
        ["crop-marks", "bleed-marks", "cmyk"]
    );
    assert_eq!(PrintToggle::Cmyk.label(), "CMYK colour");
    assert_eq!(PrintToggle::OutputIntent.label(), "Embed CMYK profile");

    let print = PrintSettings {
        cmyk: true,
        ..PrintSettings::default()
    };
    assert!(PrintToggle::Cmyk.value(&print));
    assert!(!PrintToggle::OutputIntent.value(&print));
}

// ── The dialog, in a real window ────────────────────────────────────────────

/// A surface for the dialog to live on: it draws it and remembers what it was
/// asked to do.
struct Host {
    state: ExportHandle,
    session: Rc<RefCell<Session>>,
    requests: Rc<RefCell<Vec<ExportRequest>>>,
    closed: Rc<RefCell<bool>>,
}

impl ExportHost for Host {
    fn run_export(&mut self, request: ExportRequest, cx: &mut Context<Self>) {
        self.requests.borrow_mut().push(request);
        cx.notify();
    }

    fn close_export(&mut self, cx: &mut Context<Self>) {
        *self.closed.borrow_mut() = true;
        cx.notify();
    }
}

impl Render for Host {
    fn render(&mut self, _window: &mut gpui::Window, cx: &mut Context<Self>) -> impl IntoElement {
        export_dialog(&self.state, &self.session, cx)
    }
}

/// Open a window with the dialog in it, and the state it draws from.
fn open(
    cx: &mut gpui::TestAppContext,
    session: Session,
) -> (Entity<Host>, &mut VisualTestContext, ExportHandle) {
    let model = model_of(&session, &[]);
    let state = Rc::new(RefCell::new(ExportDialogState::new(model)));
    let handle = Rc::clone(&state);
    let session = Rc::new(RefCell::new(session));
    let (root, window) = crate::engine::ui::test_window(cx, |_, _| Host {
        state,
        session,
        requests: Rc::new(RefCell::new(Vec::new())),
        closed: Rc::new(RefCell::new(false)),
    });
    (root, window, handle)
}

/// Draw the dialog in the window and settle.
fn draw(root: &Entity<Host>, window: &mut VisualTestContext) {
    // GPUI 0.3 hit-tests only inside the window, so the window must hold the whole area drawn.
    window.simulate_resize(size(px(700.0), px(1600.0)));
    window.draw(
        point(px(0.0), px(0.0)),
        size(px(700.0), px(1600.0)),
        |_, _| root.clone().into_any_element(),
    );
    window.run_until_parked();
}

/// The bounds of an element the dialog draws.
fn bounds(window: &mut VisualTestContext, selector: &'static str) -> gpui::Bounds<gpui::Pixels> {
    window
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("the dialog draws {selector}"))
}

/// Whether the dialog draws an element.
fn drawn(window: &mut VisualTestContext, selector: &'static str) -> bool {
    window.debug_bounds(selector).is_some()
}

/// Click the center of an element the dialog draws.
fn click(window: &mut VisualTestContext, selector: &'static str) {
    let target = bounds(window, selector);
    window.simulate_click(target.center(), gpui::Modifiers::none());
    window.run_until_parked();
}

/// Press one key.
fn press(window: &mut VisualTestContext, keystroke: &str) {
    let keystroke = crate::engine::keymap::parse_keystroke(keystroke).expect("a keystroke");
    window.update(|window, cx| window.dispatch_keystroke(keystroke, cx));
    window.run_until_parked();
}

/// Type text into whatever has the focus.
fn type_text(window: &mut VisualTestContext, text: &str) {
    for character in text.chars() {
        press(window, &character.to_string());
    }
}

#[gpui::test]
fn the_dialog_draws_its_sections(cx: &mut gpui::TestAppContext) {
    let mut session = Session::new();
    let card = frame(&mut session, "Card");
    add_export(&mut session, card, json!({ "format": "png" }));
    let (root, window, _state) = open(cx, session);
    draw(&root, window);

    for selector in [
        "export-dialog",
        "export-close",
        "export-layers",
        "export-preset-0",
        "export-preset-7",
        "export-size-field",
        "export-size-field-value",
        "export-suffix-field",
        "export-preview",
        "export-one",
        "export-bleed-field",
        "export-print-crop-marks",
        "export-print-bleed-marks",
        "export-print-cmyk",
        "export-layout-flutter",
        "export-layout-ios",
        "export-layout-android",
        "export-whole-fig",
    ] {
        assert!(drawn(window, selector), "the dialog draws {selector}");
    }
    assert!(
        !drawn(window, "export-print-output-intent"),
        "the profile row waits for CMYK"
    );
    assert!(
        !drawn(window, "export-whole-jam"),
        "a design file is not a board"
    );
    assert!(
        !drawn(window, "export-motion-json"),
        "a still page has no timeline"
    );
}

#[gpui::test]
fn clicking_a_preset_drafts_its_size(cx: &mut gpui::TestAppContext) {
    let mut session = Session::new();
    frame(&mut session, "Card");
    let (root, window, state) = open(cx, session);
    draw(&root, window);

    click(window, "export-preset-1");
    {
        let state = state.borrow();
        assert_eq!(state.model.selected, 1);
        assert_eq!(state.model.size, "2x");
    }

    click(window, "export-preset-5");
    let state = state.borrow();
    assert_eq!(state.model.selected, 5);
    assert_eq!(state.model.size, "1x", "SVG is 1x: its size means nothing");
    assert!(state.model.suffix.is_empty());
}

#[gpui::test]
fn the_export_buttons_ask_the_host(cx: &mut gpui::TestAppContext) {
    let mut session = Session::new();
    let card = frame(&mut session, "Card");
    add_export(&mut session, card, json!({ "format": "png" }));
    let (root, window, _state) = open(cx, session);
    draw(&root, window);

    click(window, "export-one");
    click(window, "export-layers");
    click(window, "export-layout-ios");
    click(window, "export-whole-fig");

    let requests = root.read_with(cx, |host, _| host.requests.borrow().clone());
    let commands: Vec<&str> = requests.iter().map(|request| request.command).collect();
    assert_eq!(
        commands,
        vec![
            "file.export",
            "file.exportLayers",
            "file.exportLayers",
            "file.export"
        ]
    );
    assert_eq!(requests[0].params["ids"], json!([card]));
    assert_eq!(requests[0].extension, Some("png"));
    assert_eq!(requests[1].params, json!({ "ids": [card] }));
    assert_eq!(
        requests[2].params,
        json!({ "ids": [card], "layout": "ios" })
    );
    assert_eq!(requests[3].params, json!({ "format": "fig" }));
}

#[gpui::test]
fn typing_a_size_and_a_bleed(cx: &mut gpui::TestAppContext) {
    let mut session = Session::new();
    frame(&mut session, "Card");
    let (root, window, state) = open(cx, session);
    draw(&root, window);

    click(window, "export-size-field");
    type_text(window, "512w");

    click(window, "export-bleed-field");
    type_text(window, "3mm");
    press(window, "enter");

    // A length the engine cannot read leaves the bleed alone.
    click(window, "export-bleed-field");
    type_text(window, "nonsense");
    press(window, "enter");

    let state = state.borrow();
    let (size, drafted, bleed, text) = (
        state.model.size.clone(),
        state.model.drafted_size(),
        state.model.print.bleed,
        state.bleed.clone(),
    );
    assert_eq!(size, "512w", "the first key replaces the drafted size");
    assert_eq!(drafted, Some(ExportSize::Width { value: 512.0 }));
    let three_mm = 3.0 * 72.0 / 25.4;
    assert!(
        (bleed - three_mm).abs() < 1e-9,
        "3mm as points, got {bleed}"
    );
    assert_eq!(text, "3 mm", "the draft goes back to the committed length");
}

#[gpui::test]
fn the_cmyk_row_adds_the_output_intent_row(cx: &mut gpui::TestAppContext) {
    let mut session = Session::new();
    frame(&mut session, "Card");
    let (root, window, state) = open(cx, session);
    draw(&root, window);
    assert!(!drawn(window, "export-print-output-intent"));

    click(window, "export-print-cmyk");
    draw(&root, window);
    let profile_row = drawn(window, "export-print-output-intent");

    click(window, "export-print-output-intent");
    click(window, "export-print-cmyk");
    draw(&root, window);
    let profile_row_gone = !drawn(window, "export-print-output-intent");

    let (cmyk, intent) = {
        let state = state.borrow();
        (state.model.print.cmyk, state.model.print.output_intent)
    };
    assert!(profile_row, "the profile row follows CMYK");
    assert!(profile_row_gone, "and leaves with it");
    assert!(!cmyk);
    assert!(!intent, "the output intent goes with CMYK");
}

#[gpui::test]
fn the_close_button_asks_the_host_to_close(cx: &mut gpui::TestAppContext) {
    let session = Session::new();
    let (root, window, _state) = open(cx, session);
    draw(&root, window);

    click(window, "export-close");
    assert!(root.read_with(cx, |host, _| *host.closed.borrow()));
}
