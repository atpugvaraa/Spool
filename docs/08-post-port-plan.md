# After the UI port: adopt, optimise, trim, phase out figcraft

Written by OpenCode (read-only review) on 2026-12-20 at the owner's request. A proposal, not a contract: docs/01–03 still govern.



## Where the docs say Spool is

- `docs/07-ui-port-map.md`: UI parity is ~**100 ✅ / 2 🟡 / 2 🔧 / 2 ⬜ / 2 ⛔** of 108 units (egui reference is 96,462 lines over 181 files; Spool's frontend is already 173,074 lines).
- `docs/04-implementation-roadmap.md`: the current milestone is **"engine parity behind a source-backed boundary"**; its check 1 (delete the document model, rebuild from source + `lamine.yaml`, project byte-identical) is marked **unverified**, and Owner B storage is "the largest single piece of new work".
- `docs/05-figcraft-adoption-audit.md`: only ~12 of 34 supported Owner A properties round-trip; Owner B has no home; the disposability guarantee is contingent on `lamine.yaml`.
- `docs/02-document-and-source-model.md`: A = authored CSS, B = `lamine.yaml`, C = derived, D = session. `vendor/figcraft` is frozen; `crates/ui-egui` and `crates/collab-net` are not in the workspace.

---

## 1. What to adopt or replace next

1. **Finish the port's open rows first** (`docs/07`): `board connect/facilitate` (`app/src/engine/canvas/board_connect.rs` was being written by another agent), `frame add/stats` (`app/src/engine/canvas/frame_labels.rs`), `updates_ui` (`app/src/engine/dialog_updates.rs`) once the backend seam is decided (`PENDING_ARCHITECTURE.md` §2), and the `variables_panel` dialog remainder (`app/src/engine/dialog_variables.rs`). `online/server files` and `plugins_ui` stay blocked by the deferred server and plugin policy.
2. **Adopt `gpui-kit` for standard chrome before adopting anything else.** The largest Spool-owned surface is hand-rolled chrome: buttons, dropdowns, menus, fields repeated per panel. `gpui-kit`'s inputs/menus would delete hundreds of lines from `app/src/engine/widget_*.rs` and the per-panel `text_field`/`dropdown`/`menu_box` copies. Acceptance: one shared widget module, panels importing it, no per-panel duplicates.
3. **Use `elygpui` for layout patterns only.** Its docs are about structuring GPUI views; Spool already has a working layout style (`docs/06` conventions), so take patterns (element composition, test seams), not a dependency.
4. **Use `gpui-liquid-glass` narrowly for materials.** The editor theme in `app/src/theme.rs` is flat dark; translucent materials belong to presentation chrome (`app/src/engine/present.rs`, device chrome in `app/src/engine/present_layout.rs`) and popovers, not to every panel. Adopting it globally would fight the flat design.
5. **Keep `gpui`/`gpui_platform` pinned** (`app/Cargo.toml`) and keep reading `https://gpui.rs/docs/` as the API source of truth; do not adopt a component library that pins a different GPUI revision.

---

## 2. Optimising the app (render path, startup, memory)

6. **Render path.** Keep the retained renderer + worker (`app/src/canvas_render.rs`, `app/src/engine/canvas/render_worker.rs`) and the detail worker (`app/src/engine/present_detail.rs`). Next wins, in order:
   - wire the detail worker's no-op wake callback (`DetailWorker::new(|| {})` in `app/src/engine/present.rs`) so a finished detail requests a frame instead of waiting for the next event;
   - stop re-submitting unchanged frames (already done via `would_repeat`), and coalesce overlay/marquee repaints to the animation frame rate (`needs_repaint`, `app/src/engine/canvas.rs`);
   - measure before adding: `crate::diagnostics` already reports paint and pointer timings, so use `ui.inspect`/`frameTimes` before touching the pipeline (this matches `docs/01`'s "no new subsystem without a measured bottleneck").
7. **Startup.** Lazy-build heavy panels and their state (the `Inspector` currently constructs ~30 panel state cells eagerly in `app/src/inspector.rs::new`); build font/text state on first text use (`app/src/engine/canvas.rs` already defers layout); keep locale catalogs baked at build time (`app/build.rs`, already done); avoid reading the whole project twice on open (`read_project` in `app/src/engine/source_edits.rs` and `app/src/project_open.rs` both clone the sources map out of the document).
8. **Memory.**
   - Remove per-frame deep clones: `VariablesModel` clones in `app/src/engine/panel_variables.rs`, `rows.to_vec()` in `app/src/engine/panel_versions.rs::click`, `Dragging` in `app/src/engine/layers.rs`, `PaintTarget` per menu tab in `app/src/engine/panel_colorpicker.rs`. Share with `Rc`/`Arc` instead.
   - Keep the `Arc<Document>` structural sharing (`docs/03`) and the `Arc<Vec<Row>>` row cache (`app/src/engine/layers.rs`).
   - Cap caches: the icon cache, font preview cache (`MAX = 2000`) and detail texture already have bounds; keep the renderer's texture cache bounded too.
   - Do not hold large `Vec` copies in test-only selectors (the `Box::leak` helpers) once the app suite runs here.

---

## 3. Where the redundant code is, and what minimum functionality suffices

9. **Shared helpers copied per panel** (my review evidence):
   - `params(entries)` + `id_list(ids)`: `app/src/engine/panel_stroke.rs`, `app/src/engine/panel_components.rs`, `app/src/engine/panel_typography.rs` → one `engine::json` helper.
   - two-decimal number formatting: `app/src/engine/canvas.rs::fmt`, `app/src/engine/panel_scale.rs::number`, `app/src/engine/panel_frame_presets.rs::number_label`, `app/src/engine/panel_stroke.rs::format_number`, `app/src/engine/panel_vector.rs::fmt` → one `format_number`.
   - `civil_from_days`: `app/src/engine/home_recents.rs` and `app/src/engine/panel_usage_chart.rs` → one date helper.
   - character-command detection: `app/src/engine/layers.rs` and `app/src/engine/panel_mind_outline.rs` → one keymap helper.
   - the "toggle menu + clear draft" block repeated 5+ times in `app/src/engine/panel_devmode.rs` → one `toggle(menu)` method.
   - `text_field` scaffold duplicated in `app/src/engine/panel_icons.rs`, `app/src/engine/dialog_menu_input.rs`, `app/src/engine/panel_export.rs` → one widget (or `gpui-kit`'s).
10. **Minimum functionality that suffices:** the source layer only needs the properties the writer can express (`docs/05`: ~12 of 34 Owner A properties today). Rather than chasing all ~130 engine properties, extend round-tripping property-family by property-family (flex longhands, per-corner radii, paints), and for everything else show the value read-only with the reason (`docs/06` §7 already states this rule). Delete dead placeholder UI and unused state instead of annotating it (`#[allow]`→`#[expect]`→remove, as done in this session).
11. **Owner B storage is the real minimum:** without it, roughly half the model cannot survive reopen (`docs/02`, `docs/04`, `docs/05`). Implement it in `crates/spool-source/src/manifest.rs` (the schema already carries many Owner B fields).

---

## 4. Phasing out the vendored figcraft engine, crate by crate

The dependency list is in `Cargo.toml` (workspace) under "vendored figcraft engine crates". Proposal: replace leaves first, keep the engine facade last, and use a temporary adapter crate (`crates/spool-compat`) so the app compiles after every phase.

12. **Phase 0 — freeze the contract (now).** Add the disposability test (`docs/04` check 1): open a `.spool` project, drop the document, rebuild from `HTML/CSS/SVG + lamine.yaml`, assert byte equality. Also add `cargo tree -p Spool` snapshot to CI. Acceptance: test exists and passes or is honestly marked failing.
13. **Phase 1 — `figcraft-geom` → `spool-geom`.** It is kurbo plus helpers; Spool already depends on kurbo directly. Replace imports with kurbo + Spool types. Acceptance: no `figcraft_geom` in `app/src`, geometry tests pass.
14. **Phase 2 — `figcraft-color` → `spool-color`.** Map to `craft-color`/kurbo colour types; keep the 8-bit conversion helpers in one place. Acceptance: colour round-trip tests, no `figcraft_color`.
15. **Phase 3 — `figcraft-text` → `spool-text`.** Already backed by harfrust/skrifa/icu_segmenter in the workspace. Acceptance: shaping, caret and IME tests (canvas text, typography panel).
16. **Phase 4 — `figcraft-pathops` → `spool-pathops`** (kurbo offset/boolean or a thin wrapper). Acceptance: path tests in `app/src/engine/panel_vector.rs` and canvas outline tests.
17. **Phase 5 — `figcraft-svg`, `figcraft-pdf`, `figcraft-format`, `figcraft-vectordrawable` → `spool-svg`, `spool-pdf`, `spool-format`, `spool-vectordrawable`.** These are import/export edges: usvg, krilla and image are already workspace dependencies. Acceptance: file-open/save/export round-trip tests (`spool-cli`, project save/open).
18. **Phase 6 — `figcraft-render` → `spool-render`.** Replace with GPUI primitives or tiny-skia/vello (both available in the workspace). Keep the worker protocol (`render_worker.rs`) and the `View`/`Options` shapes until the swap is proven. Acceptance: `docs/07`'s render/worker tests, the blit-vs-overlay geometry test, pixel tests.
19. **Phase 7 — `figcraft-layout` → `spool-layout`.** Adopt taffy (CSS flex/grid) so Owner A flex becomes the layout authority rather than a Figma emulation; this is where `docs/02`'s "auto-layout is authored as flex" decision pays off and `docs/04` check 4 becomes testable. Acceptance: authored `display:flex` equals engine auto-layout result on a fixture set; divergences characterized in `docs/`.
20. **Phase 8 — `figcraft-doc` → `spool-doc`.** The persistent semantic document: `crates/spool-source` already reads/writes it. Define Spool's own `Document`/`Node`/variables/styles types, with `serde` for the intent journal. Acceptance: the Phase 0 disposability test, plus `.spool` open/save/reopen byte tests.
21. **Phase 9 — `figcraft-engine` (Session + command registry) → `spool-engine`.** This is the facade and the biggest piece: port `Session` (docs, tools, history), the command registry (`node.set`, `variable.*`, `proto.*`, …) and the gesture state machine in that order, command family by command family, keeping `app/src/engine/control_server.rs` and `crates/spool-cli` pointed at the same ids. Acceptance: the CLI lists the same command ids, the 2,470-test baseline is replaced by an equivalent Spool suite, and `cargo tree -p Spool -i figcraft-engine` prints "nothing depends on it".
22. **Phase 10 — delete `vendor/figcraft` from the workspace.** Remove the crates from `members` in `Cargo.toml`, delete `vendor/figcraft`, and update `docs/02`, `docs/05`, `Agents.md` and `PENDING_ARCHITECTURE.md`. Acceptance: `cargo check --workspace --all-targets`, `cargo test`, `cargo clippy -D warnings`, `cargo fmt --check`, a release `dist/Spool.app` build, and the observability test still byte-identical.
23. **Deferred leaves:** `figcraft-collab`/`figcraft-plugin` map to `spool-collab`/`spool-plugin` and per `Agents.md` must not be started until assigned; `crates/ui-egui` and `crates/collab-net` are already excluded and only disappear with the vendor tree in Phase 10.

**Where this is my judgment vs documented:** items 3–8 and the crate-to-replacement mapping are my judgement drawn from the dependency graph and the ownership docs; items 9–11 are direct review evidence; item 12 and the milestone framing are `docs/04`'s own acceptance checks; the "frozen vendor, deferred plugin/collab" constraints are `Agents.md`'s.

One caveat I should state: the GPUI UI port being ~100/108 done does not mean the engine is small to replace. `vendor/figcraft/crates/engine` plus `doc` are the deepest layers, which is why the plan puts them last and surrounds them with acceptance tests first.
