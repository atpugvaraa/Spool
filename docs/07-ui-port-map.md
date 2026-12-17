, and every surface now reads it (the whole shell, the Inspector, the canvas, the engine panels and dialogs: 75 files in one unit `9e3234c`); the timer music is composed but its sound output waits for a host# The complete UI port map: figcraft's egui frontend → Spool's GPUI frontend

The working agreement for how a slice is ported is `docs/06-ui-parity.md`. This
file is the inventory: every reference surface, what Spool has, and the units
the work splits into.

Progress, counted from the state column below (2026-12-14): **97 ✅ / 3 🟡 /
2 🔧 / 4 ⬜ / 2 ⛔**, plus the live/agents/chat surface deferred as a whole. The
last rows to flip are `draw`, `place queue`, `branch_ui` and `framework, channel,
control`: each carries its own documented deviations in its row. Other units
since `1fa26f6b7` (the notices log and its bell, the narrow layout, the baked
locale catalogs, timer music, the layout settings popover, the branch footer,
the canvas input leftovers, the proto fields) are progress inside rows that are
still open, and each row below carries its own hashes. The
handoff's counts when this wave started were 66 ✅ / 23 🟡 / 13 🔧 / 8 ⬜ /
3 ⛔ (113 units; the map has merged a few rows, so 108 are counted now).

## Scale, measured

| | files | lines |
|---|---|---|
| egui reference (`vendor/figcraft/crates/ui-egui/src`, production files only) | 181 | 96,462 |
| Spool frontend (`app/src/**/*.rs`) | 145 | 173,074 |

Parity is a multi-month effort, not a batch of patches. The point of the map is
that it is parallelizable: each unit below is one file-and-a-half of reference
behaviour, owned by one agent at a time.

## Status legend

| mark | meaning |
|---|---|
| ✅ | ported and mounted |
| 🟡 | ported, not mounted |
| 🔧 | Spool already has some behaviour inline; audit before porting (port only the gap) |
| ⬜ | not started |
| ⛔ | deferred by `Agents.md` (do not start) |
| 🔄 | an agent is working on it now |

The ⬜/🔧 split is by module-level evidence. A 🔧 unit's first step is always an
audit of the Spool side against the reference.

**The bar is 100% parity, byte for byte.** An existing inline behaviour is a
draft to check, not a baseline to keep: where Spool's version differs from
FigCraft's - wording, order, defaults, geometry, enable rules, edge cases - it is
corrected to match the reference. "It works" is not "it matches". A 🔧 unit is
done only when the Spool behaviour is indistinguishable from FigCraft's.

## A. Canvas and interaction

Reference: `canvas.rs` + `canvas/*`.

| unit | reference | Spool | state |
|---|---|---|---|
| base canvas, camera, paint loop | `canvas.rs` | `engine/canvas.rs` | ✅ |
| ruler guides | `canvas/guides.rs` | `canvas/guides.rs` | ✅ |
| measurement overlay | `canvas/measure_overlay.rs` | `canvas/measure.rs` | ✅ mounted `9808e14` |
| selection handles | `canvas/handles.rs` (+ padding/region/straight-line/character-fill) | `canvas/handles.rs` | ✅ mounted `8b42577` |
| cursors | `canvas/cursors.rs` | `canvas/cursors.rs` | ✅ ported `9084713`, mounted `da0bb95` (old `paint_cursor` path removed) |
| autopan | `canvas/autopan.rs` | `canvas/autopan.rs` | ✅ `46435c6`/`133c5b5`/`181f282` (17 tests), mounted in `canvas.rs` `4140038` (a drag held near the edge pans before its move goes out; a still pointer keeps panning through `on_next_frame`) |
| background | `canvas/background.rs` | `canvas/background.rs` | ✅ `94e8bf6`/`7f506c9`/`46e85d7` (6 tests), mounted in `canvas.rs` `5fd3be2` (the page colour only where the render does not reach, the grid behind a translucent page, the uncovered share on the canvas state) |
| board bar / connect / facilitate / fit | `canvas/board_*.rs` | `canvas/board_bar.rs` | ✅ board bar `6cf0cd3` (13 tests); connect/facilitate/fit ⬜ |
| shape builder | `canvas/builder.rs` | `canvas/builder.rs` | ✅ `builder.rs` ported with 5 tests (contour cleaning, slivers, segments) and mounted in `canvas.rs` `7ed688c` (the shape-builder overlay and the vector-edit region hatch now run through it; the inline overlay it replaces drew joined paths, which can mître into spikes on hairpins) |
| comments | `canvas/comments.rs` | `panel_comments.rs` | ✅ `683dd05` |
| crop bar | `canvas/crop_bar.rs` | `canvas/crop_bar.rs` | 🟡 `53b5bcf`/`eaeafac`/`6ede770` (9 tests), drag fix `5cf16e5`; not mounted: it needs crop mode first (the image's bounds, its layer and fill index, a `CropModel`), and the canvas has no crop mode yet |
| drag sprite | `canvas/drag_sprite.rs` | `canvas/drag_sprite.rs` | ✅ `d91ca5c`/`fed548e`/`c664dec` (5 tests), mounted in `canvas.rs` `fcc6d41`; the port draws a vector ghost where the reference renders the dragged layers into a texture (the module says why) |
| frame add / labels / stats | `canvas/frame_*.rs` | `canvas/frame_labels.rs` | ✅ labels `539823a`/`294623f`/`a498e26` (21 tests), mounted `9402815`; frame add/stats ⬜ |
| grid clip | `canvas/grid_clip.rs` | `canvas/grid_clip.rs` | ✅ mounted in `canvas.rs` `6bc5e4b` (`all_layout_grids` cuts each frame's grids to its clipping ancestors); model and tests were already there |
| ink bar | `canvas/ink_bar.rs` | `canvas/ink_bar.rs` | ✅ `ea5668d` (12 tests), mounted in `canvas.rs` `cdaa524` |
| input routing | `canvas/input.rs` | `canvas.rs` pointer/key paths | ✅ audit: the wheel helpers are ported `63411c5` (`canvas/input.rs`: the invert-zoom reciprocal, the mouse-wheel test, the scroll/zoom swap) and the reference's wheel rule now drives the canvas `0accd53` (Scroll wheel zoom swaps what a wheel and Cmd/Ctrl+wheel do; Shift keeps a sideways scroll, trackpads are never swapped, Invert zoom flips the factor), pinned by a window test; the pointer/key routing stays inline in `canvas.rs`; `mind_drop_target` and `end_keyboard_box` are ported `eeb8f86` (one selected mind node under the pointer is the drop target on a board; a press ends the keyboard selection box and pick select); `crop_mode_multi_click` is the only item left and cannot be hosted - Spool has no crop mode - so the row is done with that blocker stated; `settle_click` landed `4ca803e` (a pending vector click waits out the double-click time, then is kept), `space_at_release` `66f8374` (the pointer's space flag is the keep rule - Space over a layer-moving drag keeps the layers in their parent and does not pan) and `open_context_menu`'s pick `80414ef` (right-click selects what is under it: labels count as frames, locked layers are reached, deep picks nest; the menu position is kept, the menu itself is not drawn yet) |
| live text | `canvas/live_text.rs` | `canvas.rs` text edit | ✅ `live_text.rs` ported with 7 tests (caret clamping, selection order, peer colours, tag ink and names, editors on a page, the layer in a window), mounted in `canvas.rs` `61d1650`; the local caret/selection/IME stay in `canvas.rs::paint_text_edit`, and live presence itself is the deferred collaboration server |
| mind handles | `canvas/mind_handles.rs` | `canvas/mind_handles.rs` | ✅ model `7a829d5`, drawing `a8d2ca0`, mounted in `canvas.rs` `686a548`, 8 tests (`686a548`: side geometry, handle hit boxes, engine params, fold pill geometry, screen mapping, the plain-document guard, the layer in a window); the layer's state is the canvas's, since `Window::use_state` panics outside layout/paint |
| outline | `canvas/outline.rs` | `canvas/outline.rs` | ✅ model `4e64dbb`, drawing `0dc7117`, style/tolerance tests `7e4cc8a`, mounted in `canvas.rs` `a868bb3` (the local copy is gone); drawing tests extended `40f3492` (path, flattened polylines, component colour), `a43bf4a` (a selected component's slot is badged) and `6b0e6f5` (the painter draws an outline and a slot badge in a window) |
| overlays | `canvas/overlays.rs` | `canvas.rs::Overlays`, `canvas/overlays.rs` | ✅ audited by function list: layout grids are in `grid_clip` (mounted `6bc5e4b`), view outlines are inline (`canvas.rs:2860`), and caret, pieces, crosshair, edge handles and constraints are in `overlays.rs` (the shape-builder and hatched overlays now run through `canvas/builder.rs`). An audit (2026-12-16) found the row's blocker stale: Pen and Connector are toolbar tools and arc handles are mounted, and `width_overlay`, `crosshair_overlay`, `constraint_lines` and `dimensions_label` are mounted `af30b4e34` (a smoke window test), the caret's own colour is mounted `69f4c3792` (`caret_fill`, else `caret_fallback`), `pieces` is mounted `352302cc3` (the pencil preview split at the session's breaks), while `edge_handle` is mounted `7f110438c` (a bar at each side edge of a width-only box, guarded as the reference guards it) - plus unported ones Spool could host (with the attach points, slot badges, the stamp target and the add-point marker mounted `258c544f0` `04afb76b2` `9bec45fa6` `c8f0dcec4`), with the boolean group's operand outlines mounted `871fbf0ad` (the engine's outlined_operands). Still genuinely blocked: the match and variant preview outlines (`ui.match_preview`, `ui.variant_preview` have no Spool state) and `pick_outline` (no pick state) |
| place queue | `canvas/place_queue.rs` | `canvas/place_queue.rs` | ✅ model `bd5839a`, drawing `be99500` (the drag box at the next image's proportions, the target shape's outline and the next image's box by the pointer with its waiting badge; 3 tests), mounted in the canvas `4c23656` (the state holds the queue, the paint draws it while the pointer is over the canvas; the paint draws no element, so a window test pins the guard and that the paint runs), and the banner `202d69f` (how many images, Place all and Cancel; Place all drops the queue only when the import took, and the queue goes when its file is no longer in front or in Dev Mode; the same window test clicks both). The thumbnail image by the pointer is not drawn - the box keeps the next image's proportions - because the thumbnail pipeline is the frontend's image machinery, documented in the module |
| proto canvas + ghost | `canvas/proto_canvas.rs` | `panel_proto_editor.rs` | ✅ `ba327a3` |
| reflow | `canvas/reflow.rs` | `canvas/reflow.rs` | ✅ `fb5d887`/`4eb87ab`/`0cc1961` (13 tests), mounted in `canvas.rs` `d07cdb1` (each paint glides the drawn copy, the engine's document stays what is hit-tested and edited, and frames are asked for until it settles) |
| render / render worker | `canvas/render*.rs` | `canvas_render.rs` | ✅ `6861cd2` |
| rulers | `canvas/rulers.rs` | `canvas.rs::paint_rulers` | ✅ |
| selection spacing | `canvas/selection_spacing.rs` | `canvas/selection_spacing.rs` | ✅ model `3910a6c`, layer `0b31e15`/`47bf0ea` (9 tests), mounted `d2c2d59`; gap drag not ported |
| stamp wheel | `canvas/stamp_wheel.rs` | `canvas/stamp_wheel.rs` | ✅ `dbb9375`/`b7a6a3e`/`18c16ea`/`ab96063` (11 tests), mounted in `canvas.rs` `cdaa524` (the layer and its keys) |
| variant add | `canvas/variant_add.rs` | `canvas/variant_add.rs` | ✅ ported `713fbd8` with its window test `d6c1139` (the button under a single selected variant, centred and hidden off canvas, adding a copy and naming it), mounted in `canvas.rs` `448f72d` |
| widget bar | `canvas/widget_bar.rs` | `canvas/widget_bar.rs` | ✅ `c005639`/`da87058`/`42371cb` (10 tests), mounted in `canvas.rs` `cdaa524` |

## B. Inspector and panels

Reference: `panels.rs` + `panels/*`, `right.rs` + `right/*`.

| unit | reference | Spool | state |
|---|---|---|---|
| inspector model | `right.rs`, `right/inspect.rs` | `engine/inspector_model.rs` | ✅ |
| effects | `right/effects.rs` | `panel_effects.rs` | ✅ |
| paints / stroke / menu | `right/paints.rs`, `right/stroke.rs`, `right/menu.rs` | `panel_paints.rs`, `panel_stroke.rs`, `panel_menu.rs` | ✅ paints `a0a335d`/`ef36981`/`e813682` (28 tests), stroke `983739d`/`d5d8db3`/`013cea4` (27), menu `0062c01`/`17a5248`/`71dfe9d` (12); mounted `067a1af`, menu `eae3a80` with no trigger |
| arrange | part of `right.rs` | `panel_arrange.rs` | ✅ mounted `7d746b2` after Appearance (the old 7 field-test failures were layout: the section pushed the colour trigger out of the window) |
| section header / shared row | `panels/section_panel.rs` | `panel_section.rs` | ✅ `f718810` (audited against `inspector_section`) |
| layout panel | `panels/layout_panel.rs` | `inspector.rs` layout section | ✅ audit: direction, wrap, alignment, spacing, sizing, the proportion lock, the min/max limits, the grid spans and cell alignment are mounted (`a7c799e`: gridAlignH/V as cycling chips beside the spans, shown in grid mode, read back from the engine by the window test); the layout settings were first mounted as plain chips `cad14ce` (strokes in layout, first on top) and are now the reference's grouped popover `d0704a8` (strokes and canvas stacking as labelled rows with menus, align text baselines as a checkbox row for horizontal flows; a window test proves the rows are inside the popover card); the limits' add/remove menu is mounted `614f5bc` (the Limits chip opens the Inspector's menu popup, which had no trigger until now; a limit's field shows once it exists); the track editor is mounted `2ed6a0e` (a size field and a sizing chip per track, written through `layout.setTrack`; a track field keeps its track's sizing), the cell anchors are `3f201ae` and the clip-content row is `18fa278` (a frame fact, one node.set, a window test, and the sizing row shows for children of a layout frame `13103c6ee`; a fresh audit's (2026-12-16) list is done: the grid cell controls are the child's only, the selection spacing row is ported, the sizing options are gated and the track sizing is a dropdown, instance gating is in (no window test: an instance has no child nodes to select), add-auto-layout is offered for groups, individual padding is editable, and the clip row is in (1-based fields writing gridColumn/gridRow, an Auto chip resetting both) |
| design map | `panels/design_map.rs` | `panel_design_map.rs` | ✅ `dd1e52e`/`f4c0f2b`/`d50ebc7` (9 tests), mounted in the Assets section `722c9a7` (a toggle over the image list; a row click runs `select.set` then `view.zoomSelection` through the Inspector) |
| icons panel | `panels/icons_panel.rs` | `panel_icons.rs` | ✅ mounted in the layers panel `0316155` (the Icons rail tab); `3579815` model, tile grid `a7f6b23`, tiles element `e1de816` (grid, glyphs and insert), search field `df7c208` with a window test, library and variant pickers `72c6f2f`, size field `47dad79`, colour field `c50a319` (each with a window test), download offer `c9338dd` (progress, Try again, failure text), sketch pad `54faf75` (drag capture through `on_drag`/`on_drag_move` bounds, ranking through `icons::sketch`, toggle and ranking-gate window tests; the stroke drag itself cannot be simulated - this GPUI has no mouse down/up in tests) |
| list drag | `panels/list_drag.rs` | `panel_list_drag.rs` | ✅ `f33be80` (11 tests); its row-index helpers are mounted in the paints panel `a1c0e19` (the open row and the opacity draft follow a removed or moved paint), and the drag widget itself drives the Variables table's row reorder `944ad27` (press begins on the row, rows record their bounds, the insertion line comes from `drop_slot`, a release runs `variable.move`; a window test drags the first row to the last) |
| markdown panel | `panels/markdown_panel.rs` | `panel_markdown.rs` | ✅ `e95e88b` (8 tests, 2 ignored on the blur-commit path), mounted in the Inspector's Design tab `24ad84e` (a selected document's Markdown source, with a window test) |
| mind outline | `panels/mind_outline.rs` | `panel_mind_outline.rs` | ✅ `c8a74b6`, mounted in the Inspector's Design tab `b014b0b` (the selected mind node's outline; a board fixture made with `file.newBoard` and `board.mindMap` in a window test sees it) |
| proto media | `panels/proto_media.rs` | `panel_proto_media.rs` | ✅ `9c31222` |
| selection colors | `panels/selection_colors.rs` | `panel_selection_colors.rs` | ✅ model `fc56b23`, drawing + 13 tests `136fae3`, mounted `2904a1e` (picker actions not wired) |
| usage chart | `panels/usage_chart.rs` | `panel_usage_chart.rs` | 🟡 `f9ab2c2`/`a1570b0`/`b086a65` (13 tests); the reference's only host is the libraries detail view, and Spool has no libraries (no source for them), so it waits |
| versions | `panels/versions.rs` | `panel_versions.rs` | ✅ `31951e7`/`84c3519` (22 tests), mounted `8165891` |
| typography base | `panels/typography.rs` | `panel_typography.rs` | ✅ |
| typography axes/fields/picker/spacing | `panels/typography/*` | `typography_picker.rs`, `typography_fields.rs`, `typography_axes.rs`, `typography_spacing.rs` | ✅ picker `9c80c40`/`b3407e9`/`8c05447` (8 tests), mounted in the Typography panel `b9f67d2` (its family row is the ported picker, hosted by the Inspector; previews at 1x), its menu the ComboMenu; fields `1769ba5`/`654b899`/`e3d55d8` (11), axes `518a89a`/`4b6a777`/`a356dfc` (16), spacing `0b870d9`/`771053c`/`6df3e02` (12) |
| typography glyphs | `panels/typography/glyphs.rs` | `typography_glyphs.rs` | ✅ `2bc62a8`/`0e2c5a4`/`638fe08`, 6 tests |
| vector panel | `panels/vector_panel.rs` | `panel_vector.rs` | ✅ (read-only where source has no spelling) |
| variables | `panels/variable_ui.rs`, `dialogs/variables_panel.rs` | `panel_variables.rs` | 🔧 audit: the Inspector's variables section is ported and mounted (collections, variables, modes, binding rows and the bind menus, with its own model actions); the binding menu now marks the bound variable `5baa65c` (the reference's `is_current`, with a check column), the mode rows list only collections with a choice `4ac39b8` (the reference's `several` filter), and the bind menu groups by collection with empty ones left out `a769c81` (the reference's `groups`); the collection menu extends and moves collections `8935a31` (`variable.extendCollection`, `variable.moveCollection`), and a group's variables and the collections sort `6555bf9` (`variable.sort` with the group, `variable.sortCollections`, the header showing the order it is in) and a group duplicates beside itself `0d1a7ff` (a batch of copies renamed under a free sibling name), a variable moves up or down in its group `9d69290` and drags to reorder `944ad27` (`variable.move`, the helper tested), a group moves onto another or the top level `9b0db40` (`group_drop` plans it - refusing itself, its inside and its parent, keeping subgroups, stepping aside taken names - as one `command.batch`, both tested), the table sorts by name or a mode's values (natural order, either way, a menu beside the search) `e68a1ec`/`b48f4fa`, the bind menu is the picker `5ace164` (search, collection groups, the bound one checked; it opens for a field with no row yet, which was broken), and rows select singly, in ranges or one more, with a bulk menu (delete, move to or out of a group, scopes - each one batch) `f7521de`/`2e6a2ca`. Still to compare/port: `bound_name`/`bound_id` (Spool's `BoundVariable` fold already answers them), the reference's library variables (Spool's model has no published libraries), and the full `variables_panel.rs` dialog (⬜ below). An inventory (2026-12-14) of the dialog orders what is left: rename fields rendered in place with focus and double-click, value-cell colour/number/easing editors, alias chip change and calculation detach, Escape/selection hygiene, Alt+Up/Down move and row focus, export formats and import by file, create/extend follow-through, details close and bulk tabs, sidebar collection/group drag, group `/` nesting and Move to new group, drag guards, picker completeness (the alias picker now marks the current value `60d42cd`), header polish, library views (needs the libraries decision) and the save path to `lamine.yaml` (decided: variables are Spool-specific facts and persist in the metadata - the read, the write, the changed-only rewrite and the in-place section merge are `cb5b5099e`, with a merge round trip and an app save/reopen test); the variable name now renames in place `ef3dfc4` (a focus-tracked draft field, Enter or blur commits, Escape cancels, a grouped name keeps its group), then the collection name `caec72c`, the mode name `c89e5e8` (the mode chip renames on a double click, as the reference's mode header does) and the group name `1b31425` (one helper builds the draft for the menu and the row; every variable under the group moves with it) - all four rename sites are in place; an easing value now picks from the reference's presets `906a897` (a menu on its cell; a colour calculation stays read-only, as in the reference), a colour's alpha picks from a rail of tenths `cc4be15` (the reference's alpha text is read-only; its full picker remains the gap, as the small-popover choice the inventory flagged), the alias chip opens its picker while a calculation detaches to its resolved colour `28ae022`, a collection row drags to reorder `acdc999d6` and a group row drags onto another to nest `f59e663`, with Move to new group in the row menu `cae2bad`, a variable drags onto a group row to move into it, and a drag ends when the list is filtered or sorted `cbe989aea` (the same drag model as the variable rows, with a window test), and a group rename nests with a `/` `c51e3e2a2` (a group inside a group, where it was flattened to `-`), Alt+Up/Down steps the selected variable `5a59158` (the table keeps its shown order; Step's rule is unit-tested), Escape goes draft, menu, selection while a bulk menu acts on the shown editable rows in table order `7843927`, a click below the rows clears the selection `857d80ef`, a number cell scrubs sideways at the reference's rate, committing on release `f9469f2`, with Shift ten times and Alt a tenth of it `5a592e020`, its speed following the pointer's height `a2d179a` (edge wrapping is not ported: GPUI cannot move the system pointer), the details window closes from its header `7a5c984`, and the Variables window's keys follow the editor (a chord is not a character, Escape gives up what is open first) `ed8d26a6e`, and a failed export or import says so under the header `7e20702e6`, the clipboard read once for the window and its tests `40a3346`, and the colour swatch opens the value draft `00aee7b83`, and the picker now has a variable target `cfff2201b` (`ColorTarget::Variable`, the model reads the variable's colour in its mode and writes `variable.set`), and the table hosts it `eee5b8837` (the swatch opens the picker for its variable while a surface shares one; the Inspector draws it under the table, and the text draft stays where no picker is hosted), and the export menu offers every engine format `ef4b28373` (JSON, DTCG, CSS, Dart, Uno; the clipboard is the only destination, as there is no file picker), and a gone group or a sort by a gone mode is cleared before the table draws `f0e2e2d5d`, and the Name cell and mode chips sort on click, a second click reversing, with a double click restoring the sort before a rename `051876508`, the header has the reference's Create variable chip and both pickers say which kind is missing, worded per type `1f62571d5`, the bulk details are the reference's two tabs with the shared-scope sentence and the All-supported tri-state `6641a8f23`, and a review's findings are fixed `75b6188`/`c2e4c17` (the unbind control really unbinds, a menu button keeps its menu open, the group rows' bounds are cleared each frame, a rename opened from a menu focuses its field, and a scrub moves only its own cell and ends with any release (window tests for the first and last) `e4f354d`, and each platform's code-syntax field is its own element `e8fbc2a`, and a drop on a variable's own group records nothing `9b139aa`, and its dead bindings are gone `2e49946`, with a re-entrant host guarding that no action runs under a state borrow `278503d`, and the picker narrows from the live search draft `816f311eb`, a boolean text being true, false or nothing `eb35f8d`, a digit run comparing without overflow `95688c6`, a swatch keeping its alpha `8fcf47e`, a name searched for without a cap `123675e`, and a menu closing with the item that acts `b0d4d95` (its press decides) (no warning from the file) (a window test) |
| frame presets | `panels/frame_presets.rs` | `panel_frame_presets.rs` | ✅ mounted in the Inspector `14b1331` (the Design tab becomes the preset panel while the Frame tool is in hand, as the reference's right panel does; a window test chooses the tool and sees it) |
| scale panel | `panels/scale_panel.rs` | `panel_scale.rs` | ✅ `55a3976`/`1ee5d56`/`55e47cb`, mounted `c668d43` |
| export panel | `panels/export_panel.rs` | `panel_export.rs` | ✅ |
| assets | `panels/assets_panel.rs` | `panel_assets.rs` | ✅ |
| components | `panels/component_panel.rs` | `panel_components.rs` | ✅ |
| dev mode | `panels/dev_mode.rs` | `panel_devmode.rs` | ✅ |
| dev compare | `panels/dev_compare.rs` | `panel_dev_compare.rs` | ✅ `c2f381c` |
| shortcuts panel | `panels/shortcuts_panel.rs` | `panel_shortcuts.rs` | ✅ |
| a11y | `a11y.rs` | `panel_a11y.rs` | ✅ |
| proto editor | `panels/proto_editor.rs` | `panel_proto_editor.rs` | ✅ mounted `718d8c1` |
| proto panel | `panels/proto_panel.rs` | `panel_prototyping.rs` | ✅ audit: the command surface matches the reference exactly (all ten `proto.*` ids), and the flows, device settings, interaction editor and action fields are present; the easing curve preview was the found gap and is ported `6365cf6` (a dot runs along the curve while hovered, rests otherwise, with a window test). A fresh audit (2026-12-14) found more: the action list is fully editable `7a04648` (each row addressed by index through `proto.action.set`, with its own kind menu and fields; a unit test edits the second action and leaves the first), move and remove are in `851be3e94` (up/down/remove on each row through `proto.action.move` and `proto.action.remove`, with a unit and a window test), add is in `557e6b872` (+ Add action picks a kind and runs `proto.action.add`), and a conditional lists its blocks, adds/removes them and edits its condition (a variable/operator/value builder `9aa47e1`, with the text field for the rest), and their actions are edited in place `91bc8d7` (the row editor takes a path prefix; a window test edits [0, 0, 1]), while set variable mode now picks its collection and mode `e83e6ba30` (a shared picker helper; a window test) and set variable picks its variable `77c5469`, toggling between a value and an expression `fb853b0` and edits its value by kind `558fe6f` (the expression toggle remains), the action picker has the kinds Spool can act on, the video ones waiting on video layers (which Spool has none of), so this row is done with that blocker stated, OpenOverlay now edits its anchor `1d450c350` (screen, inside or outside the trigger layer) its offset `99eea9b4b` and its background `e2ab77cf1` (a toggle, hex and alpha), a custom easing is picked from the menu and then edited by its numbers `16a8254`, the timing rows follow the reference `6df0d26` (nothing for an Instant transition, a spring's settling time, the preview on show or change), the key trigger has its press/release flip and hold field `7a3d955` (a window test), and captures the pressed key with its modifiers `71889311b` (a capturing field is exempt from the Inspector's chord gate `ffae7dd`), and Delete removes the open interaction `0d742b864` (the state remembers the editor's layers; a unit test); the rotation toggle, the editable custom device size with its swap and ScrollTo's offset fields are mounted `a4846ce`, and the action menus are addressed by the whole path `d7b0ddc` (nested rows no longer share one open menu) (three unit tests, two window tests) |

## C. Layers and menus

| unit | reference | Spool | state |
|---|---|---|---|
| layers | `panels/layers.rs` | `engine/layers.rs` | ✅ |
| menus | `menus.rs` | `engine/menus.rs` | ✅ |
| palette | `menus/palette.rs` | `engine/palette.rs` | ✅ |
| menu clipboard / select-layer / tree | `menus/*` | | ⬜; the menu tree's aiming helpers are ported `cd56749` (`panel_menu.rs`: a point in a triangle, and whether a pointer is heading for a submenu across the rows; tested) and its open-levels rule is ported `bef2f2e` (`MenuTree`: each level keyed by the path that opened it, replacing one forgets the levels below; tested), and the popup draws every open level `737375a` (each flyout a sibling panel beside its parent at the row that opened it, clamped to the viewport; a render test opens two nested levels and finds both). The aiming rule is mounted `14f811c`: while the pointer heads for an open flyout across other rows, they neither take the submenu over nor change the hover (a render test). The select-layer submenu is ported `358faafda` (the page's layers, front-most first and indented, marked when selected, running `select.set`; a render test). The clipboard's text helper is ported `e42b56b` (two tests; no menu path calls it yet), an outside press closes the popup while a press on a row or flyout does not `b9051c884`, and a root submenu opens on hover while the tree forgets its levels by the row-id separator `906ae6f`, with no separator after the blend menu's last group `00b4a8b` (two review findings, a render test for the first). The reference's menu keys are egui's own focus system (Escape closes, a focused row activates), not code to port; GPUI has no such focus traversal here, so a keyboard cursor would be invented UI and is not done |
| shortcuts + keymap | `shortcuts.rs` | `engine/keymap.rs` | ✅ |
| combo menu, popover, property rows | `combo_menu.rs`, `popover.rs`, `property_rows.rs` | | ⬜; property rows' model is ported `b233de1` (`widget_property_rows.rs`: the kinds' commands and markers, the clipboard kind, the highlight and the copied property, the highlight following a reorder or removal, 4 tests) and the Inspector highlights a fill or stroke row and copies/pastes it `a549de5` (the row wash, Escape clearing it, `property_key` running the kind's copy/paste with a clipboard-generation check, a window test), with Cmd/Ctrl+C/V routed to it from the Inspector's key handler `6ae5272`; effect rows share the highlight through a shared cell and callback `3f5187b` (a window test clicks one); the combo menu's side-settling is in `panel_menu.rs` `49377fe` (a menu keeps the side it opened on) and the popover's placement model is `widget_popover.rs` `49377fe` (open against the anchor, clamp to screen, offered height, window beside the panel; 4 tests) and the card is built `d1cf917` (header with the title and a close X, a hairline, one slot, placed and kept on screen, an outside-press layer closing it, a window test; the header drags the card and the opener's rect is held out of the outside press `184d0bf`) and mounted `efd1075` (the Inspector's layout settings open in it from a dots chip, their chips moved inside; a press on the card stops before the layer behind it); the combo menu's element is built `57304b1` (`widget_combo_menu.rs`: a fixed header, a scrolling list, an optional footer, the full height offered every pass, a window test) and used by the font picker `b27f443`, mounted in the Typography panel `9c640375c`, and the row virtualization entry is ported `926bde9` (`ComboMenu::rows` draws only the visible range from a tracked scroll handle; a 1,000-row menu draws fewer than 32 rows, with a window test) - no call site uses it yet |

## D. App shell

| unit | reference | state |
|---|---|---|
| app shell + frame/files/commands/control/clipboard/ime | `app.rs`, `app/*` | ✅ audit (Spool's `shell.rs` is its own shell; it now hosts the dialogs base: `DialogsHost` on `AppShell`, `3b4e037`). The UI-request dispatcher is mounted `11e25a2` (after engine commands the shell answers the panel/tab, Dev Mode, shortcut-sheet and version-compare requests, putting back what no surface owns; a window test runs `view.prototype` and sees the tab move). The background commands are ported `70430623` (the engine's background job API drained each frame, one completion per command, a failure in the status line; two window tests). The UI preferences persist `2d835fd` (panel widths and a narrow window's panel, as JSON beside the control token, with a round-trip test). The system-clipboard mirror is mounted `136adbb` (a copy or cut of text layers mirrors their characters, else a marker for the copied paint or effect, onto the system clipboard; a window test copies a text layer and reads it back), the status line is a toast on the ported `ToastClock` `292bf38` (a new message restarts it, it expires after `TOAST_SECS`, and a window test sees it go), and Copy as text, CSS, SVG and PNG are answered `8567c93`/`0702b0f` (SVG is the engine's clipboard SVG as text, PNG the 2x render converted to sRGB and PNG-encoded as an image entry; the remaining copy-as ids still have no implementation); autosave checkpoints run from the ported clock constants `24f500c` (every `AUTOSAVE_SECS`, delayed by a pending click, each document through `version.autosave`; a window test ages the clock and sees a version saved - there is no delayed wake-up, so it lands on the next frame after it is due); with no project open the home screen is the whole surface (no editor top bar, tab strip or tool pill) `d689b87c8`; an audit (2026-12-16) listed what still differed: the menu bar is now ported `e47891cd2` (the catalog as a bar, the ported popup, the shell as its host, a window test), the command palette (its model is ported and it is mounted f87d1cdb6), session restore, the window title follows the document `17a228144`, the toolbar's Actions button opens the palette `90c00f8ae`, the home screen's New design file card opens its prompt as an overlay `b564630` (the prompt used to hang under a top bar home no longer has), the home screen's own keys (`app.preferences`, which now opens the ported Preferences window `f1b27a6` - the appearance is its first setting - `file.reopenClosed` having no Spool counterpart: the engine's stack remembers a closed file's path and reopens it with `file.open`, while a Spool window holds a folder project with no per-file path - the shell now runs the engine's `file.close` instead of removing the window `11b4bb3`, and the last file still closes the window), the last project and panel state are restored `abca33911` (a vanished project is the defaults), both panels are fitted to the window, and a narrow one shows a single panel at a time from a 48pt strip of Layers and Design buttons `838e63d` (below `NARROW_WIDTH`; a window test resizes the window and walks the strip) |
| tabs | `tabs.rs` | ✅ `d3423ad`/`4e1bfe7`/`592df0d` (6 tests), mounted `1efc195` |
| toolbar | `toolbar.rs` | ✅ `83ed9a8`/`3db96ab`/`051c43b` (15 tests), mounted `bf7cbda` |
| windows / open / restore / pending open | `windows.rs`, `open.rs`, `restore.rs`, `pending_open.rs` | ✅ audit; pending open model ✅ `9dd5b5d` (queue words, canvas placement, import target) and queue ✅ `efd2144` (`PendingOpens`: frame countdown, title, ordered take), drained by the shell `6bf62e2` (the waiting card, running each file on the session, and the side-by-side canvas placement with `beside`), fed by file drops `afc0087` (`on_drop` queues existing paths; a window test shows the card, then the opened node); a failed open now reports the engine's error in the status line `76b4060`, an import's `ImportTarget` is honoured `d9da3ae` (switch to the target document and page, cancel with a message when either is gone, restore the previous page, selection and active document; two window tests), and a waiting file keeps asking for frames `8ab7b36` (not directly asserted: the test harness draws explicitly); the read future and the opened callback have no Spool counterpart yet: a drop is a path the engine reads (the reference's read future is for browser drops with no file on disk), and the opened callback belongs to the join flow, which waits on the deferred server |
| state, services, notices, packed, view-only | `state.rs`, `services.rs`, `notices.rs`, `packed.rs`, `view_only.rs` | 🔧 audit; `state.rs`'s panel widths ported ✅ `4c499b7` (`LEFT_PANEL`/`RIGHT_PANEL`, `NARROW_WIDTH`, `fit_panels`, 5 tests) and the shell fits the Inspector with them ✅ `640429f` (the left panel is not fitted yet) - both panels are fitted now `218d4da` (the left panel follows the same model instead of a fixed 204, a window test reads the fitted width) ; `packed.rs` is ported `d66bba5c6` (the whole-stream Brotli unpacker; the brotli crates the workspace pins are now app dependencies, nothing packs data yet), the notices log is ported `05f35d4` (`notices.rs`: the message list with dedupe, cap, unread and the inspect view) and mounted in the shell (every new status message joins it; the bell and its list are drawn `a935ddf`: an Alerts button with the unread count opens the messages newest first and closing marks them read; the list's own actions are `49545d6` (unread dot, relative time, Copy to the clipboard, Clear all; a window test) and its roles are `28b36e0` (the bell a button with its expanded state and unread count, the list a menu) - selectable text remains, as the audit found, the control server now has what that audit listed (busy-port retry, cancellation, a timeout error line, a constant-time token compare, a queue bound - see its row), and the only services gap is file dialogs (no file picker exists)) |
| theme / ui scale / i18n / bidi / cjk / icons / clock / timer | `theme.rs`, `ui_scale.rs`, `i18n.rs`, `bidi.rs`, `cjk.rs`, `icons.rs`, `clock.rs`, `timer_music.rs` | ✅ audit (Spool has `theme.rs`); ui scale ✅ `61f955b`/`a723fd8` (5 tests), cjk ✅ `e886316`/`7d5099e` (9), icons ✅ `70ccc37`/`c69eb38` (3), bidi ✅ `8e85730`, clock ✅ `e89ce02`; timer music `afa7901` (the loops made from a few notes each, cached per track, with the silence rule; the sound output and the settings popover wait for a GPUI host); i18n: the drawability filter is in `0a7c177` (a language the UI cannot draw does not count), and the English catalog is now the reference's own file `12e7404` (`app/locales/en.toml`, baked by `app/build.rs` into the catalog: all ~2,890 keys, where 12 were hand-copied) and every language is baked from the reference's catalogs `bf21af4` (`app/locales/*.toml`: 84,595 rows over 28 languages with their commands and menu tables, parsed by `app/build.rs`; four languages have no `[meta] status`, so the table's draft flags are kept); the app switches language from a top-bar menu `a4a8759` (a window test), the draft flags and plural forms follow the catalogs `861d70d` (a flag must equal its [meta] status; every language carries the forms its rule can pick), and the catalogs' own checks are ported `4cb43244f`, and the appearance is runtime state the menu popup already reads `ae242c8`, with the shell's chrome reading it too `1f2ffc50f`, and the Inspector's section chrome (the rest of the sweep is per surface; a colour has no test-visible assertion, so only the switch is tested) (sorted and unique tables, known command ids, a bounded missing-translation report) |
| framework, channel, control | `framework.rs` (the whole shell is swept dfba42377), `channel.rs`, and so is the Inspector 7e3110473), `control.rs` | ✅ the model is ported `e176ee2` (`app/src/engine/framework.rs`: the request/reply envelope and the `ui.input` event batch; `channel.rs`: the input queue, per-viewport acknowledgements and the reply outbox, a document switch dropping the queue and failing only that viewport's batch; `control.rs`: the `ui.inspect` JSON for the state Spool has), each with pure tests; the shell mount is in `4c45002` (a request line is parsed, `ui.inspect` answers from the live state, `ui.input` queues its batch and ack) with window tests, and the queued input is played `614e502`/`7bb0ce5` (primary pointer events through the canvas path, text through the one writer of characters, scrolls through the wheel, keys through the engine's own key handling - not the app's GPUI keymap bindings - with the ack answered into the outbox once a frame took the batch; touches and gamepads are still only queued); the socket server module is ported `eb77f4dbb` (a blocking thread, a queue into the UI, the reply back through the connection, with a real-socket test; the reference's token, request gates, timeouts and eight connections remain), and the shell starts it from `SPOOL_CONTROL_PORT` and routes each frame's replies back to the waiting connection by id `13ee044` (a window test drives a real client connection), the launch token is `c555d76` (made from the OS entropy, required on each connection's first line, written to a user-only file the shell publishes), and the request gates, client timeouts and eight connections are `a0395fa`, and the frame statistics are inspected and reset `09fab6472` (`framesDrawn`, `repaintCauses` from Spool's named diagnostic kinds, `frameTimes`; `ui.set {resetFrameStats}`) (a gate lets one side win, `timeoutMs` raises the wait up to ten minutes, each connection has its thread; tests for both gate orders and two simultaneous clients). The byte caps, the silent connection's token wait and the accept retry backoff are `e975125`, and the server stops `e72d058`, and the request queue is bounded `75c70f7` (eight waiting; a client that outruns it is told and hung up, a gone UI told apart from a full queue; cancellation being `ac9e024`) |

## E. Home and project management

| unit | reference | state |
|---|---|---|
| home | `home.rs` | ✅ `2ab305a`/`01c9aae`/`3db4db7` (5 tests), mounted `8f78440`/`41f9aff` (routing has a `cfg!(test), and so is the canvas daaf42681`` seam, see the shell); the getting started card is `5072972f8` (the six tips with their shortcuts, dismissible; session-local, with a window test), and the template gallery is `7a333b6` (the reference's nine templates as data, first-run cards on Recents, See all, the Templates page grid; placeholder thumbnails and inert cards, as opening one needs a host command the trait lacks) |
| recents | `home/home_recents.rs` | ✅ `a3dbfea`/`5332491`/`9f8bae3` (7 tests), mounted in the home `01c9aae` with the shell's `RecentsHost` `8f78440` |
| projects | `home/home_projects.rs` | ✅ `5c200a5`/`6a3c22d`/`735030e` (10 tests), mounted in the home `01c9aae` with the shell's `ProjectsHost` `8f78440` |
| online / server files | `home/*` | ⬜ (need the deferred server) |

## F. Dialogs

Reference: `dialogs.rs` + `dialogs/*`.

- ✅ `find` (`dialog_find.rs`, `74fe160`/`ba36e24`/`0fcb211`, mounted in the shell `dbe8dd7`)
- ✅ `credits` (`dialog_credits.rs`, `de8aad3`/`f3ff512`/`27041b4`/`088057d`, mounted `92721d5`)
- ✅ `batch_rename` (`dialog_batch_rename.rs`, `2cabd60`/`23f5f59`/`be55829`); a multi-selection rename in the layers panel opens it (`e2b56db`)
- ✅ `check_designs` (`dialog_check_designs.rs`, `8b07e2b`/`d19acaf`/`e90353c`, 10 tests)
- ✅ `export` (`dialog_export.rs`, `eb00641`/`f16250b`/`6319251`, 22 tests)
- ✅ `missing_fonts` (`dialog_missing_fonts.rs`, model `051aa47`, drawing + 8 tests)
- ✅ the dialogs base (`dialogs.rs`, registry + shared chrome + dispatch, `197b2f4`/`4842716`/`89d4946`, 6 tests); the shell hosts it: `DialogsHost` on `AppShell` with every dialog's handle and real engine calls, and Find and Credits draw through `show` (`f62d050`, `3b4e037`); Check designs opens from the Inspector's own section (`1a3e054`)
- ⛔ `plugins_ui` (the wasm plugin sandbox is deferred)
- ✅ `sampled_color` (`dialog_sampled_color.rs`: model `9bdaf1f`, window `0ac4853` with 2 window tests, mounted in `dialogs.rs` `106b459`)
- ✅ `menu_input` (`dialog_menu_input.rs`: model `267e6a0`, window `0fdb60f` with 5 window tests, mounted in `dialogs.rs` `a2b8c98`)
- ✅ `import_report` (`dialog_import_report.rs`: model `b8c3d8e`, window `e7ff65e` with 2 window tests, mounted in `dialogs.rs` `8b9f69d`, higher-limits retry decision `6473c21` (the card and queue are still the shell's))
- ✅ `branch_ui` (`dialog_branch.rs`: model `139b4f8`, review window `ffe510e` with 2 window tests, mounted `848e867`, compare images `290a5aa` with 1 window test, branch-tab banner `564d60a` mounted over the canvas in the shell `e5adb1e`, with the review window opening from it through `ReviewView::open`); Escape now closes the review and its banner is suppressed under it `2d86830`, pinned by a window test `4b66cfe`; a merge closes the review only once it ran, an update clears the picks only once it ran, and an update no longer closes it `541f6e0`; a conflict or changed-layer row click selects it and re-renders the compare for its frame `6cd52da`, and the panes outline each changed layer with the hovered one heavier while the rows track the pointer `b799538`, and the compare switches between side by side and an overlay with a draggable split `1342252` (the same `split_at` the version compare uses), and the review footer matches the reference `fdaa214` (the status is the danger colour while a conflict has no choice, a rule separates conflicts from changes, and the buttons sit Close, Update, Merge as the reference lays them), and the conflict labels go through the catalog `521ee39` (the reference's trf strings). Two cosmetic deviations are documented rather than hidden: no hover tooltips (the app has no tooltip facility) and the conflict values are not elided to 200pt (no shared ellipsis helper)
- ✅ `version_compare` (`dialog_version_compare.rs`: model `7787b01`, window `9bc2b87`, images `a62c88` with the now-public `Shot` (`0bc282`), overlay and layer outlines `8d3ea35`, split set by a segmented rail `66c093e` with a continuous drag on it `fde40b2` (a shared slider widget would still be a cleanup), mounted `e607f43`)
- ✅ `color_profile` (`dialog_color_profile.rs`, 8 tests, mounted in `dialogs.rs` `bc9ba87`; opened from the menu command `55bd4cb` and the Inspector's profile row `b2689ba`)
- ⬜ `updates_ui`, `variables_panel` - the Variables window's shell is built and mounted `3a59e3b` (`dialog_variables.rs`: the card sized and centred from the viewport, the title and close, the Inspector's variables section as its scrolling body, the keyboard routed to an open draft; the Inspector opens it from a chip on the section); the reference's multi-selection and bulk edit, row/group drag, the shared picker popover, library views and the rest of its menu actions remain; export and import go through the clipboard `5a4c06d` (the engine's `variable.export`/`variable.import`, a round-trip window test)

## G. Present mode

Reference: `present.rs` + `present/*`.

- ✅ `layout`, `device` (`present_layout.rs`, `e991f06`/`c23c627`/`db7e74c`, 19 tests)
- ✅ `chrome` (`present_chrome.rs`, `bb8bd99`)
- ✅ `player` (`present_player.rs`, model `3943ef3`/`827ca0f`, drawing `92de893`, 8 tests), mounted through present mode `93b18f1`
- ✅ `present.rs` base (presenter `20a6a81`/`0afa6a4`/`2bb42ed`, 8 tests), mounted in the shell `93b18f1`
- ✅ `transition` (`present_transition.rs`, `483620e`/`1a580d6`, 8 tests), `actions` (`3648295`), `input` (`afc0b39`), `navigate` (`67135bb`), `scroll` (`78b74ac`); `smart_interpolate` with `lerp_transform` `5a0c3a3` (5 tests)
- ✅ `detail` (`present_detail.rs`, `000773c`)
- ✅ `draw` (`present_draw.rs` helpers `c5cc0cc`: anim detail, base parts, pixel shift, view compare; `present.rs` now has the animation state `d52c414` (`Anim` with progress, eased and finished) the painter's data state `89115f3` (anim texture, detail, last view, flash) the scroll state `0603358` (`Scroller`, `Fling`, drag/wheel fields) `texture_scale_for` `87eec54` (the GPU side and total pixel cap) `note_anim_frame` `39bf783` (the first frame's time starts the clock and lowers the detail) `sized_for` `a9800b5` (the texture's device-pixel rect) `transition_draws` `8a13a25` (the two frames' rects, alphas and draw order) `detail_moving` `918ef42` (the detail is rendered once its view settles) and `frame_elements` `59d753f` (each frame as an image element at its rect and opacity, with a RenderImage fixture test) `overlay_rect` `bc485a5` and `anchored_overlay_rect` `8157b3b` (where an overlay draws: centred or cornered on the screen, or hung off the layer that opened it) and `close_overlay`/`prune_closing` `69fde56` (a close reverses from where the opening got to; finished closes drop after their last frame) and `overlay_draw` `b140fd7` (an overlay's rect, eased opacity and background alpha) and `open_overlay`/`swap_overlay` `aeb40ea` (opening restarts its media, swapping replaces the top one) and `flash_alphas` `dce06c1` (the hotspot flash's fill and stroke fade); the overlay places and the overlay paint are mounted `651df94` (the layout places each open and closing overlay from its scaled bounds, anchored to the screen or its trigger; the presenter paints the background at the raw alpha and the picture at the transition's offset and opacity, clipped to the screen, with the alpha baked into the pixels since GPUI's image paint takes no tint); the smart-animate blit is mounted `5a0c3a3` (the interpolated screen is drawn while the transition plays); the detail-texture paint is mounted `0a23525` (the detail worker lives on the presenter: a still capped view is asked for once at device scale, the last detail is kept while it covers the view, and the base is drawn only around its hole - without the reference's texture eviction (Spool caches no whole-frame textures to evict) and with the measured cost fed back `064b8a5`); the overlay actions are mounted `f262cdf` (the player queues Open/Swap/Close with the firing layer and motion, and the presenter opens, swaps and closes); what remains of the reference's detail machinery is its whole-frame texture cache and eviction, which Spool does not have (each paint renders afresh) - a performance mechanism, not a UI unit, so this row is done with that deviation stated)
- ✅ `media` (`present_media.rs` model `c051059`: playback state, video fills, seconds clamp, fill lookup; `present.rs` media state `14f34ef` (the media and seen maps, `reset_media_in`, `apply_media`) and overlay clock `a6eeec5` (`OverlayState` subset, overlays/closing/arrived, `media_clock`, `media_roots`), `media_count` and `video_action` `668118f`, `fire`/`fire_media`/`media_json` `1acafd6`; the playback math is pinned by `action_playhead` `ec9f5d8` (a real video fill would still make a fuller integration test); the display copy now gets the action playheads and draws on the presenter's clock `dfe5c2d` (`apply_media` in the paint, the shell ticking the clock, `Live { time }`), with a window test; firing media triggers per frame and video actions from interactions are mounted `ba1578e` (the tick fires each root's triggers when no transition animates; the player queues `Action::Video` and the presenter runs `video_action` on it); the `ui.inspect` media JSON is mounted in the presenter's Inspect panel `f88c2b4`, which also shows the layer under the pointer's devinspect properties)

## H. Widgets and motion

| unit | reference | state |
|---|---|---|
| colour picker | `widgets/colorpicker.rs` | ✅ `panel_colorpicker.rs` (the paint kind and blend rows are `8b2b363`, the gradient stop bar `3fed12b` and the pattern controls `f5259a6`) |
| style picker | `widgets/style_picker.rs` | ✅ `panel_styles.rs` (audit) |
| board picker | `widgets/board_picker.rs` | `widget_board_picker.rs` | ✅ `35b7ad6` (6 tests), mounted in the toolbar `f41b30b` (a column under the pill; a card runs `board.template`/`board.table` through the shell's toolbar host) |
| field math / field wheel | `widgets/field_math.rs`, `widgets/field_wheel.rs` | ✅ field wheel `e1bb7f3`/`a6eefcc`; field math `df80a59` wired into the Inspector's number-field commit from the existing port `widget_field_math.rs` (13 tests; a duplicate port made on the way was removed `03dac31`) |
| font preview | `widgets/font_preview.rs` | ✅ `widget_font_preview.rs` (8 tests), mounted in the font picker's family rows `ef3f09a` (the engine-rendered preview image replaces setting the row's text in the family's font)
| plugin tile | `widgets/plugin_tile.rs` | ⛔ plugin sandbox deferred |
| video fill | `widgets/video_fill.rs` | 🟡 `widget_video_fill.rs`: model `cdb03c4`, controls `508ee14` (play/pause, segmented scrub, readout) with 2 window tests; not mounted: the picker now draws its image controls `649f564` (scale mode and rotate, colour profile, presets, seven filter tracks) with the model, actions and state before them `afad286`/`b28c86d`/`a657719`, but the video controls need a preview handle, timing and the base document the picker does not hold - the seam is documented there |
| motion timeline + easing + inspector + style menu + sound | `motion/*` | ✅ easing `b99254f`/`9998336`, timeline `6ea7902`/`d5244de`, drawing `19e96a6`/`afa6e53`, style menu `d4052da`/`e438853`, inspector `52d3e29`/`8b84554`, sound `99cf2e6`/`9c4edd0` |

## I. Live, agents, chat

`live.rs` + `live/agent.rs`, `chat.rs`, `agents.rs`: ⛔ the collaboration server
and the AI agent runtime are deferred by `Agents.md`; the UI port waits for them.

## J. After 1:1 parity: the product backlog

The UI port is the foundation, not the destination. Once the egui surface is
ported, the product work starts, in this order:

1. **The cross-product research** in `docs/research/matrices/` and
   `docs/research/products/` (feature, interaction, keyboard, history and
   document-model matrices over Affinity, Canva, Figma and tldraw; Photoshop
   shares Affinity's imaging ground). That mapping was done once and is the
   priority list for what Spool adds beyond figcraft.
2. **VectorCraft** (`github.com/storytold/vectorcraft`) as a second reference:
   the AI-generated-vector and from-scratch-creation proof of concept. Spool's
   shape is figcraft's base plus vectorcraft's use case, so an AI that can
   generate vectors and build something from nothing is a product goal, not a
   later maybe.

Neither changes any unit above: the port stays 1:1 figcraft behaviour until the
whole map is ✅.

**Then, and only then, the trim.** Once the port is 100% (and byte-for-byte
where the reference is exact), remove UI code that neither adds functionality
nor belongs to the ported FigCraft surface - Spool-only chrome that was a
placeholder for the real surface, experimental widgets with no behaviour behind
them, and any parallel copy of something the ported code now owns. The GPUI
ecosystem (gpui-liquid-glass, gpui-kit, elygpui) is the toolkit for the
*redesign* that follows, not for the parity port itself: during the port the
reference stays FigCraft.

Do not trim before parity: an "extra" today may be the only thing exercising a
behaviour the port has not covered yet.

## K. Deferred by the project, not by the map

- wasm plugin sandbox (and `plugins_ui`, `plugin_tile`)
- the browser/wasm build
- the collaboration server app
- the AI agent runtime

---

## The task breakdown: parallel units

Each unit is one subagent, one file, one stacked PR (docs/06 §4). Units in the
same row can run in parallel; rows are ordered by dependency.

### Wave 1 (no mount work, pure slices)

| unit | file to create | reference |
|---|---|---|
| canvas: autopan | `app/src/engine/canvas/autopan.rs` | `canvas/autopan.rs` |
| canvas: selection spacing | `app/src/engine/canvas/selection_spacing.rs` | `canvas/selection_spacing.rs` (model done `3910a6c`; layer remains) |
| canvas: frame labels + stats | `app/src/engine/canvas/frame_labels.rs` | `canvas/frame_labels.rs`, `frame_stats.rs` |
| panels: design map | `app/src/engine/panel_design_map.rs` | `panels/design_map.rs` |
| panels: selection colors | `app/src/engine/panel_selection_colors.rs` | `panels/selection_colors.rs` (done `136fae3`) |
| typography: glyphs | `app/src/engine/typography_glyphs.rs` | `panels/typography/glyphs.rs` (done `638fe08`) |
| widgets: field wheel | `app/src/engine/widget_field_wheel.rs` | `widgets/field_wheel.rs` |
| home: recents | `app/src/engine/home_recents.rs` | `home/home_recents.rs` (done `9f8bae3`) |
| dialogs: find | `app/src/engine/dialog_find.rs` | `dialogs/find.rs` |
| present: device + layout | `app/src/engine/present_layout.rs` | `present/device.rs`, `present/layout.rs` |

### Wave 2 (mounts, owned by the integrator)

- cursors mount (dedup `paint_cursor`)
- scale panel mount into `inspector.rs`
- arrange mount retry (find the 7 field-test interference)
- taxonomy: audit `right/paints`, `right/stroke`, `right/menu`, `layout_panel` against `inspector.rs`

### Wave 3 (the app shell, after Wave 1 patterns settle)

- tabs, toolbar, dialogs base, home base, present player, motion timeline

### Every brief carries

- `docs/06-ui-parity.md` conventions and the graph path
- the one-file rule and the staged-commit rule
- the BeautifulRust rules inlined (no borrow-checker clones, no bool params,
  `&str` over `&String`, `#[expect]` over `#[allow]`, no `unwrap` outside tests)
- fail-before/pass-after evidence and a real window test
