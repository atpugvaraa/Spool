<p align="center">
  <img src="docs/images/spool-icon.png" width="112" alt="Spool icon">
</p>

<h1 align="center">Spool</h1>

<p align="center">
  A native design editor where the design <em>is</em> the code.<br>
  Built by students at <a href="https://www.instagram.com/gdg.tiet/">Google Developer Groups, TIET</a>.
</p>

<p align="center">
  <a href="#try-it">Try it</a> ·
  <a href="#what-works">What works</a> ·
  <a href="#for-ai-agents">For AI agents</a> ·
  <a href="#how-it-fits-together">How it fits together</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

![The Spool editor](docs/images/editor.png)

Spool is a desktop editor for interfaces, graphics and prototypes. You draw on an infinite canvas,
the way you would in Figma. A Spool project is a folder of plain HTML, CSS and SVG, so you can read
it, commit it, and open it without Spool.

It is an early-stage student project. Expect rough edges, and please report them.

## Try it

You need [Rust](https://rustup.rs) 1.100 or newer. The first build downloads and compiles a lot, so
give it time.

```sh
git clone https://github.com/atpugvaraa/Spool.git
cd Spool
cargo run -p Spool
```

Open the example project instead of the Home screen:

```sh
cargo run -p Spool -- app/fixtures/landing.spool
```

On macOS, `app/scripts/package-macos.sh` builds `dist/Spool.app`. Windows needs the Visual Studio C++
build tools. The [setup guide](docs/development/getting-started.md) has the details for each system.

## What it looks like

Try an idea on a branch, then see it next to the original:

![Two branches of a landing page, side by side](docs/images/branches.png)

| Start from a template | Link screens into a prototype |
|---|---|
| ![Home, with starter templates](docs/images/home.png) | ![A prototype, with links between screens](docs/images/prototype.png) |

| Lay out a dashboard | Variables with light and dark modes |
|---|---|
| ![The Dashboard template on the canvas](docs/images/dashboard.png) | ![The Variables window](docs/images/variables.png) |

## What works

- **Draw and arrange:** frames, shapes, pen and vector editing, text, images, masks, boolean
  operations, alignment, snapping and guides.
- **Auto layout** with direction, wrap, gap, padding, grid and size limits.
- **Design systems:** components and variants, variables with modes, shared styles.
- **Branches and history:** Spool saves as you work and names each save after what changed. Branch
  a project, compare branches as pictures, merge what you like and prune the rest. Pruning never
  deletes anything. This is [Loki](docs/11-loki.md), Spool's version control.
- **Prototypes:** triggers, actions, transitions and a presentation view.
- **Whiteboards:** stickies, connectors, stamps, mind maps and tables.
- **Dev Mode:** inspect a layer and get code for the web, SwiftUI, UIKit, Compose, Flutter and more.
- **Files:** open Figma, Sketch and Adobe XD files. Export PNG, JPG, WebP, SVG, PDF and Android
  vectors.
- **Command palette** with `⌘K`, and the keyboard shortcuts you know from other design tools.

### Not there yet

- **Saving to source covers part of this list.** Text, position, size, names, some styles, and
  created, copied or deleted layers are written back to HTML and CSS. Prototype interactions,
  boolean groups and many other properties are not, and the panel tells you when an edit stays in the
  editor only.
- **AI chat** is not in the app.
- **Live collaboration** has its engine and server here, but the app is not connected to them.
- **Plugins** have a sandbox, but no finished interface.

The [roadmap](docs/04-implementation-roadmap.md) tracks what comes next.

## For AI agents

An agent gets a branch and a folder of its own. It edits plain HTML and CSS there, and its work shows
up in Spool as a branch you can compare and merge. Your open project is not touched.

```sh
cargo run -q -p spool-cli -- loki start MyProject.spool "make the hero bolder" --by claude

# Before and after, as one picture
cargo run -q -p spool-cli -- loki compare MyProject.spool trunk "make the hero bolder" --out diff.png
```

Every edit in Spool is a named command with JSON parameters. The interface, the command line and an
agent all use the same 768 commands, so an agent can change one property without redrawing the page.

```sh
# Find commands
cargo run -q -p spool-cli -- list-commands --filter align

# Let a program drive the running app over a local port
SPOOL_CONTROL_PORT=7878 cargo run -p Spool
```

The control channel is described in [engine/docs/control-protocol.md](engine/docs/control-protocol.md).
An MCP server lives in `engine/crates/mcp`. It has no command to start it yet.

## How it fits together

```text
MyProject.spool/
  pages/*.html   styles/*.css   assets/*.svg     what you designed
  lamine.yaml                                    layer names, order and links to the source
```

| Folder | What is in it |
|---|---|
| `app/` | The desktop app: canvas, panels and dialogs, in Rust with [GPUI](https://gpui.rs) |
| `crates/spool-source` | Reads a `.spool` project into the editor and writes edits back |
| `crates/spool-loki` | Save points and branches of a project |
| `crates/spool-cli` | The command line |
| `engine/` | Document model, layout, text, rendering, file formats, commands, collaboration |
| `website/` | The website, in Next.js |

Two rules hold it together. HTML, CSS and SVG are the design, and Spool never keeps a second copy of
their values. Every change goes through a command, so it can be undone, scripted and tested.

## Contribute

Spool is a [GDG TIET](https://www.instagram.com/gdg.tiet/) project, and first contributions are
welcome. You don't need to know the whole codebase.

1. Read [CONTRIBUTING.md](CONTRIBUTING.md) and pick one small problem.
2. Run the tests for the part you change:
   ```sh
   cargo test -p Spool panel_export
   ```
3. Open a pull request, and add your GitHub name to the About window.

Good places to start: a panel in `app/src/engine/`, a property that doesn't save to source yet in
`crates/spool-source`, or an engine crate we want to replace with our own, such as `geom`, `color`
or `layout`.

## Licence

Spool is [MIT licensed](LICENSE). It includes code from other open-source projects, listed with
their licences in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
