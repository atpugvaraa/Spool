# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

**Read `Agents.md` first.** It is the binding rulebook for agents here: write scope, protected files,
the `engine/**` rules, property-ownership rules, what is deferred, git rules and the final
report format. This file does not repeat it; it adds commands and the cross-file architecture.

## Commands

Spool is a Cargo workspace rooted at `Cargo.toml`, with one lockfile at the root. The app package is
named `Spool` (in `app/`); its tests run from the root or from `app/`.

```sh
cd app && cargo run                                  # starter scene
cd app && SPOOL_PROJECT=./fixtures/landing cargo run # dev override: any dir holding lamine.yaml
cargo run -p Spool -- path/to/MyProject.spool        # the product path: a *.spool directory

cargo test --offline                                 # whole workspace
cargo test --offline -p Spool spool_project::        # one module's tests (name filter)
cargo test --offline -p Spool some_test_name -- --exact --nocapture
cargo test --offline -p spool-source

cargo fmt --all -- --check
cargo check --offline
cargo clippy --all-targets
git diff --check

app/scripts/package-macos.sh                         # release build -> dist/Spool.app + zip
```

- Use `--offline` once deps are cached. Never `cargo update`: GPUI is pinned to an exact crates.io
  version (`=0.3.0`) in `app/Cargo.toml` on purpose. The component libraries in
  `docs/09-ui-adoption-plan.md` build on it, so moving it is a deliberate change made for all of them.
- Engine command catalog (the data behind every edit):
  `cargo run -q -p spool-cli -- list-commands --filter <substr> --json`.
- `app/mutate_*.sh` / `mutate_*.py` are mutation harnesses: each breaks one invariant and requires a
  test to fail (e.g. `cd app && ./mutate_spool_project.sh`). Some point at files that have since
  moved (`mutate_ops.sh` targets `src/operations.rs`, which no longer exists), so check the target
  before trusting a harness.
- Tests must pass on macOS, Windows and Linux with no CI: gate platform-specific tests with `#[cfg]`
  and name the platforms you did not run.
- `website/` is a separate Next.js project (Bun 1.4.2; `bun run lint`, `bun run build`) with its own
  `website/AGENTS.md`.

## Architecture

### The layers and who owns what

```text
HTML / CSS / SVG  +  lamine.yaml            (authored source: the truth, on disk in a *.spool dir)
        │  crates/spool-source                (compiles source -> engine model, and back)
        ▼
figcraft_doc::Document                       (disposable engine model)
        │  figcraft_engine::Session::execute(command_id, params)   <- the ONLY write path
        ▼
figcraft_layout / text / pathops / render::Retained  (CPU pixels, tiny-skia)
        │  app/src/canvas_render.rs           (render thread + upload into a GPUI image)
        ▼
GPUI shell, canvas, panels (app/src/shell.rs, app/src/engine/**)
```

- **Every persisted property has exactly one owner**: authored in HTML/CSS/SVG, a Spool fact in
  `lamine.yaml`, derived, or session state. The table is in `docs/02-document-and-source-model.md`,
  with evidence in `docs/research/document/property-ownership.md`. `spool-source` exists to enforce
  this; `app/src/engine_project.rs` is a thin bridge that calls it rather than a second compiler.
- **One mutation path.** UI, `spool-cli`, the control channel and future MCP/agents all edit by
  command id through `Session::execute`. Nothing in `app/src/engine/**` mutates the document
  directly. `node.set` props are defined in `engine/crates/engine/src/cmd/props.rs`: read
  prop names and value spellings there, never guess.
- **Save** (`app/src/project_save.rs`) rewrites authored files only where an edit changed them, byte
  for byte elsewhere; `lamine.yaml` only when structure changed; a no-op save writes nothing.
  `lamine.yaml` is `version: 1` and parsed strictly (unknown fields refused).
- An `<svg>` with a `data-spool-id` is one layer, a drawing (`crates/spool-source/src/drawing.rs`): its
  shapes are compiled from the markup by the engine's SVG import, have no record in `lamine.yaml` and
  are locked. Pictures in it are files in the project, cut out with a `clipPath`.
- Project loading: `spool_project.rs` (the `.spool` contract, CLI arg vs `SPOOL_PROJECT`),
  `project_open.rs`, `source_document.rs` / `source_binding.rs` (bindings = file + selector that
  must match exactly one element), `cascade.rs` (deliberately bounded CSS, not a cascade engine).

### The engine and the UI port

- `engine/` is Spool's own engine, begun from figcraft (see `engine/UPSTREAM.md`). The rules for
  changing it, and the features that must never be cut, are in `Agents.md`.
- `app/src/engine/**` is Spool's GPUI frontend, a behaviour-for-behaviour port of figcraft's egui
  frontend. That frontend is no longer in the tree: read it with
  `git show 95a48b412:vendor/figcraft/crates/ui-egui/src/<file>`. For any panel/dialog/canvas slice, read
  `docs/06-ui-parity.md` (working agreement: the egui file is the spec, the engine is not changed)
  and `docs/07-ui-port-map.md` (inventory and per-surface status) before starting.
- `app/src/engine/canvas.rs` + `canvas/` hold the canvas; `control.rs` / `control_server.rs` /
  `channel.rs` are the JSON control channel (design in `PENDING_ARCHITECTURE.md`).
- `crates/spool-cli` is the headless surface over the engine: stdout is data, stderr diagnostics,
  one JSON value in `--json` mode. It reads/writes `.figcraft`/`.json` documents and refuses
  `.spool` projects, except in `spool-cli loki`, which keeps a project's branches
  (`crates/spool-loki`, design in `docs/11-loki.md`).
- The chat box over the canvas (`app/src/shell/ask.rs`) runs an agent the person already has
  (`app/src/agents.rs`: Claude Code, Codex or Antigravity, by its own command line program) in a Loki
  work folder, so its edits arrive as a branch to compare and merge, never in the open design.
  Agents write HTML and CSS only: Loki lists the layers in `lamine.yaml` from the markup
  (`spool_source::reader::adopt`). They may not run commands. On a blank page the result goes
  straight onto the canvas.
- A design saved for the first time becomes a `.spool` project (`app/src/shell/to_project.rs`): it is
  written, read back and compared, and a `.figcraft` file is offered when something would be lost.
- `crates/gpuwry` puts a web page in a GPUI window (macOS and Windows; Linux returns an error). The
  app's chat panel (`app/src/shell/chat.rs`) uses it to show ChatGPT, Gemini and Z.ai beside the
  canvas. People use those pages by hand: Spool never reads, fills in or scrapes them.
- Window-driven behaviour (focus, key dispatch, text input) is tested with GPUI's `test-support`
  (`VisualTestContext`), a dev-dependency only; see `app/src/interaction_window_tests.rs`.

### Lints

The workspace lint table (`unwrap_used`, `expect_used`, `panic`, ... denied; `unsafe_code` forbidden)
applies only to crates that opt in with `[lints] workspace = true` — today the engine crates.
`spool-cli` sets its own equivalent `#![deny]`s. 

## Docs map

- `docs/01`–`03`: architecture contracts (protected; report conflicts, don't edit).
- `docs/04-implementation-roadmap.md`: live status and milestone acceptance checks.
- `docs/05-figcraft-adoption-audit.md`: where older docs are stale after adopting figcraft.
- `Spool.md`: orchestrator handoff and product rationale (repo state wins over it).
- Note: `Agents.md` still lists `app/src/canvas.rs` as protected; that file was replaced by
  `app/src/engine/canvas.rs`. Treat the new canvas, `main.rs` and `shell.rs` as high-coupling.
