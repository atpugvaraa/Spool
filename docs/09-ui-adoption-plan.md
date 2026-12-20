# UI adoption plan: GPUI 0.3, gpui-component, swiftui-rs, Liquid Glass, Ely

Status: planning (2026-12-20). Comes before the engine phase-out in
`docs/08-post-port-plan.md`. Nothing here is merged to `main` yet; the figcraft port
stack (#13 → #21) waits until this plan is agreed.

The goal is for Spool to look and feel better, with less hand-rolled UI code. It
should depend on maintained, opinionated components rather than naive per-panel
widgets. Behaviour must not regress: every command id, shortcut and window test
keeps working.

## 0. How the work lands

All UI adoption work ships as **one PR** from branch `ui/gpui-0.3`: the GPUI move, then each
view or component swapped for a prebuilt one, **one commit per view/component**, so every swap
can be reviewed or reverted on its own.

## 1. What each resource is (checked, not assumed)

| Resource | What it is | GPUI it pins | Licence | Fit |
| --- | --- | --- | --- | --- |
| [gpui-kit](https://gpui-kit.com/docs/) 1.0 (Longbridge) | gpui-base (behaviour) + gpui-component (styled, 75+ components), a11y, UI test driver, dock layout, virtual lists | crates.io `gpui =0.3.0` | Apache-2.0 | Best component base. **Blocked today** (see §2). |
| [gpui-component](https://github.com/longbridge/gpui-component) 1.0 | Kit's styled layer on its own | `gpui =0.3.0` | Apache-2.0 | **Resolves next to the vendored engine.** Start here. |
| [swiftui-rs](https://github.com/atpugvaraa/swiftui-rs) (fork of allui) | SwiftUI-style DSL: VStack/HStack/ZStack, modifiers, List/Grid/Lazy stacks, Text/Button/Toggle/TextField/Slider/Picker | crates.io `gpui 0.2` + `gpui-component 0.5` | MIT | Spool's view-writing layer. Needs a port to 0.3 / 1.0 (§4). |
| [gpui-liquid-glass](https://github.com/sxhxliang/gpui-liquid-glass) | An agent skill, not a crate: how to put macOS 26 `NSGlassEffectView` under GPUI's Metal layer | n/a (written against a GPUI Kit app) | see repo | Shell chrome only (§5). |
| [Ely](https://elygpui.com/docs/) ([repo](https://github.com/ELY-Open-Source/Ely-GPUI-Components)) | 1,272 components, light/dark, warm palette; documented to run beside GPUI Kit | `gpui =0.3.0` **plus** `[patch.crates-io]` to its own `ely-gpui-pre` fork | MIT | Optional, selective. The patch swaps GPUI for the whole graph: decision needed (§7). |
| [gpui.rs docs](https://gpui.rs/docs/) | Official GPUI book + migration guide | — | — | Reference for the 0.2 → 0.3 move (§3). |

## 2. Constraints found by the spike

The spike is on branch `spike/gpui-kit`, in a scratch worktree, never pushed.

1. **One GPUI per app.** Spool is on GPUI 0.2.2 from Zed git rev `397cbc84`. Every library
   above needs crates.io 0.3.0, so the move to 0.3.0 comes first, and nothing else can start before it.
2. **gpui-kit 1.0 does not resolve next to the vendored engine.** `gpui-kit` pulls `gpui-fast`,
   which needs `icu_properties ^2.4`. The engine's `craft-libs` git rev
   (`craft-i18n`) pins ICU `~2.3`. That can't be fixed without touching the frozen vendor
   tree, so the full Kit waits for the engine phase-out (or a craft-libs rev bump upstream).
3. **gpui-component 1.0 alone resolves** with `default-features = false,
   features = ["gpui-pre"]`.
4. **GPUI 0.3 needs a newer Rust.** It failed on 1.96 (`trim_prefix`). The toolchain is now
   1.100.1.
5. **Spike compile result on 0.3.0 (first pass): 7 errors in 5 files.** More may surface once
   these are fixed, and the tests were not compiled yet.
   - `KeyBinding::load` takes `&App` instead of a keyboard mapper
     (`engine/keymap.rs`, `engine/panel_shortcuts.rs`). The keymap tables are built where an `App` is
     available, or through a new constructor.
   - `Keystroke::unparse` takes the `OperatingSystem` (`engine/keymap.rs`).
   - `PlatformInput::ScrollWheel(ScrollWheelEvent)` becomes `PlatformInput::Scroll(ScrollEvent)`
     with a new `source: ScrollSource` field (`shell.rs`, the control channel's scroll input).
   - `App::open_window` returns `Task<Result<WindowHandle>>`, so it is detached or awaited instead
     of `.expect` (`main.rs`).
   - `Path<Pixels>` lost its type argument (`engine/canvas/grid_clip.rs`).

## 3. Phase A — GPUI 0.2.2 → 0.3.0 (own PR, no visual change)

- Switch `app/Cargo.toml` from the git rev to `gpui = "=0.3.0"`, `gpui_platform = "=0.3.0"`
  (and the dev-dependency `test-support`). Update the comment that explains the pin. This is a
  deliberate move, not a `cargo update`.
- Work through the [migration guide](https://gpui.rs/docs/reference/migrations/) in release
  order. The parts that touch Spool:
  - BGRA `RenderImage` / `BgraImage`: `canvas_render.rs::to_render_image`, the template
    thumbnails, screenshots in tests.
  - `ImageFormat` MIME constants.
  - `Menu` / `MenuItem` / `App::set_menus` (`app/src/engine/menus.rs`, the macOS menu bar).
  - `FontFeatures` tags.
  - Executor priority APIs, if they are used.
- Acceptance: `cargo test -p Spool` (2321 passing today), clippy clean, release build. Then a
  side-by-side check that nothing looks different. This PR changes no visuals.

## 4. Phase B — swiftui-rs on GPUI 0.3 / gpui-component 1.0 (in its own repo)

- swiftui-rs is about 8.8k lines. It uses only a small part of gpui-component: `Input` / `NumberInput`,
  `Switch`, `Slider`, `Select`, `v_virtual_list` / `h_virtual_list`, scroll and `ActiveTheme`.
  The port is mostly renames from 0.5 to 1.0, plus the GPUI 0.3 changes above.
- Rename the package from `allui` to `swiftui-rs` (the crate name is still `allui`) and keep
  the MIT licence and attribution to Antimaterial Labs.
- Keep its storybook example compiling. That is its acceptance test.
- Spool depends on it by git rev (`swiftui-rs = { git = ".../atpugvaraa/swiftui-rs", rev = … }`).

## 5. Phase C — foundations inside Spool

1. **Theme.** Map `app/src/theme.rs` tokens onto gpui-component's `Theme` (and swiftui-rs's
   `Color`), so a component library and Spool's own drawing read one palette. Light and dark
   both work.
2. **Root and assets.** Install gpui-component's `Root` and its icon assets. Spool's
   own icon set (`engine/icons.rs`, drawn in code) stays where the reference glyphs matter
   (canvas tools).
3. **Liquid Glass (macOS 26+), shell only.** Following the skill's rules:
   - Real glass only where no GPUI content sits beneath it: the rail and left panel, the
     Inspector, the toolbar pill and the tab rail. The edge panels sample the desktop; the
     in-content pills use the window's base colour.
   - Menus, popovers and search sit over content, so they get the *solid* glass form
     (opaque material colour with Tahoe geometry), never fake translucency.
   - Off on other platforms and in tests. Turning glass off must restore the
     layout exactly (a headless test forces it on, then off).
   - Pitfalls to respect: `.hover()` set twice panics. Native views ignore GPUI clipping, so
     panels slide out rather than being clipped. Class lookups panic on older macOS.

## 6. Phase D — replace hand-rolled UI, surface by surface (the line cuts)

The app is about 208k lines. The UI share:

| Area | Lines | What replaces it |
| --- | --- | --- |
| `engine/panel_*.rs` | 71.7k | swiftui-rs stacks + gpui-component inputs, selects, popovers, tooltips |
| `engine/canvas*` | 32.4k | mostly stays (engine-facing); its overlay bars use shared buttons and menus |
| `engine/dialog_*.rs` | 15.6k | gpui-component `Dialog` / `Modal`, forms |
| `inspector*` | 11.2k | swiftui-rs sections, gpui-component inputs |
| `engine/present*` | 10.2k | gpui-component chrome; device frame stays |
| `engine/home*` | 5.7k | gpui-component cards, list/grid, input |
| `engine/layers.rs` | 4.9k | gpui-component tree / virtual list |
| `engine/typography_*` | 4.8k | selects, number inputs |
| `engine/widget_*.rs` | 3.5k | deleted: gpui-component equivalents |
| menus, palette, tabs | 2.0k | gpui-component `PopupMenu`, command palette, tabs |

About 20 files each define their own `button` / `text_field` / `dropdown` / `menu_box`. Each of
those is deleted when its panel moves.

Order: shared widgets first (button, input, number input, select, popover/menu, tooltip,
scroll), then one surface per PR: Home → toolbar → layers → Inspector sections → dialogs →
panels → present. Every PR:

- keeps the same `debug_selector` ids so the window tests keep proving behaviour,
- runs edits through the same command ids,
- reports its line delta,
- adds no new custom widget where a library one exists.

## 7. Decided (2026-12-20)

1. **Pixel parity with figcraft ends here.** The major layouts are done; from Phase C on,
   Spool's own look replaces figcraft's.
2. **The libraries are used together, not picked between.** The underlying API stays GPUI;
   Spool takes prebuilt components from each:
   - **gpui-component** (later the full **gpui-kit**): the base controls, menus, dialogs, lists,
     dock and theme.
   - **swiftui-rs**: the way Spool's views are written (stacks and modifiers) over those controls.
   - **Ely**: components gpui-component lacks, and palette ideas.
   - **Liquid Glass**: the shell's material on macOS 26+.
   One palette drives all of them. Spool's tokens are mapped onto gpui-component's `Theme`, Ely's
   `Theme` and swiftui-rs's `Color`, so the mix reads as one app.
3. **Consequence: one GPUI for the whole graph.** Ely needs `[patch.crates-io]` to its
   `ely-gpui-pre` fork. A patch applies to every crate, so gpui-component, swiftui-rs and Spool
   all build on that fork too. Ely documents GPUI Kit running on it. When Ely is added (Phase C),
   the check is: the full test suite and the gpui-component gallery still pass on the patched
   GPUI. If they don't, Ely waits for its fixes to reach a crates.io GPUI release.
4. **Full gpui-kit** waits for the ICU unblock (the engine phase-out or a craft-libs bump).
   gpui-component stands in until then; the move to gpui-kit is a dependency swap, since Kit
   re-exports gpui-component.

## 8. After this: engine phase-out

`docs/08-post-port-plan.md` phases 0–10 follow, unchanged. Removing the engine also lifts the ICU pin
and unblocks full gpui-kit.
