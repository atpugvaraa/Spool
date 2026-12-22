# UI swap tracker

Live record of the hand-drawn components replaced by prebuilt ones (plan: `09-ui-adoption-plan.md`).
Libraries: gpui-component (`gpui_component`, via the wrappers in `app/src/engine/ui.rs`), Ely
(`ely_core`), swiftui-rs (`swiftui_rs`). Every swap is its own commit on `ui/gpui-0.3`.

Line count since the GPUI 0.3 move (`78c0eb11b`), `app/src` only:

| At | All of app/src | Swap commits alone | Hand-drawn clickables (`cursor_pointer`) |
|---|---|---|---|
| `07843599a` | +3,574 / −6,062 (net −2,488) | +2,951 / −5,646 (net −2,695) | |
| `9987edbe6` | +4,221 / −7,361 (net −3,140) | +3,599 / −6,946 (net −3,347) | 347 → 231 |
| `1e58f395b` | +4,895 / −9,056 (net −4,161) | since `9987edbe6`: +812 / −1,833 (net −1,021) | 231 → 179 |
| `3054221dc` | +5,353 / −10,106 (net −4,753) | since `9987edbe6`: +1,265 / −2,878 (net −1,613) | 179 → 143 |

## Done

| Component | Library | Files | Commit |
|---|---|---|---|
| Push buttons in dialogs | gpui-component `Button` | dialog_batch_rename, dialog_branch, dialog_check_designs, dialog_color_profile, dialog_find, dialog_menu_input, dialog_missing_fonts, dialog_sampled_color, dialog_version_compare | `0349ebabd` |
| Checkboxes | gpui-component `Checkbox` | dialog_find, panel_effects, panel_export, panel_proto_media, panel_prototyping, panel_typography | `bd660e3e6` |
| Text fields | gpui-component `Input` | dialog_batch_rename, dialog_find, dialog_menu_input, dialog_sampled_color, panel_icons | `75dddb311` |
| Home fields and buttons | gpui-component `Input`/`Button` | home, home_projects | `212ba6560` |
| Home sidebar rows | gpui-component `ListItem` | home | `d57029698` |
| Drop-downs | gpui-component `PopupMenu` | panel_devmode | `d0a080091` |
| Drop-downs | gpui-component `PopupMenu` | panel_stroke | `fd2fea3d8` |
| Drop-downs | gpui-component `PopupMenu` | panel_prototyping | `3ecc01bee` |
| Menus | gpui-component `PopupMenu` | panel_components | `a807674cd` |
| New Project dialog | gpui-component `Input`/`Button` | home_projects | `f67c18294` |
| Drop-downs | gpui-component `PopupMenu` | panel_colorpicker | `2dde5544e` |
| Style and Named instance | gpui-component `PopupMenu` | panel_typography | `6c7e30710` |
| Library menus | gpui-component `PopupMenu` | home_projects | `3252dd81b` |
| Type and kind drop-downs | gpui-component `PopupMenu` | panel_effects | `b6609d244` |
| Version picker | gpui-component `PopupMenu` | panel_dev_compare | `c54a3206e` |
| Filter and thread menus | gpui-component `PopupMenu` | panel_comments | `89aebb522` |
| Shortcut key caps | Ely `KbdCombo` | panel_shortcuts | `d9566baf2` |
| Collection, group, mode, variable, sort, create, alias, easing, set-mode menus | gpui-component `PopupMenu` | panel_variables, dialog_variables (tests) | `a120ddb83` |
| Segmented control (layout direction, wrap, paint on/off) | gpui-component `ButtonGroup` | inspector | `07843599a` |
| Small action buttons (create, detach, view, back, edit, update, delete, clear, place, add, reset, unbind, close, bind, remove from path, more, copy) | gpui-component `Button` (`ui::glyph`, `ui::button`) | panel_styles, panel_assets, panel_variables, panel_typography, panel_versions, shell | `c71fbd4a7` |
| Rows of chips, keys and buttons; the Comments empty state | swiftui-rs `HStack` / `VStack` | dialog_preferences, dialog_find, panel_assets, panel_shortcuts, dialog_batch_rename, panel_components, dialog_missing_fonts, panel_comments | `f29bd39fc` |
| Size presets and format menus; ⋯ and − | gpui-component `PopupMenu`, `Button` | panel_export | `2de7162da` |
| Resize to fit, Hide contents, Status, reason field, Resolve | gpui-component `Button`, `Checkbox`, `PopupMenu`, `Input` | panel_section | `45df5a975` |
| New tab, overflow list | gpui-component `Button`, `PopupMenu` | tabs | `91f44e954` |
| Tabs, view choices, close, sort menu | gpui-component `Button` (selected), `PopupMenu` | dialog_credits | `2b5e737a4` |
| Layout gap-mode menus | gpui-component `PopupMenu` | inspector | `0d1f2bfd1` |
| Version and branch More menus | gpui-component `PopupMenu` | panel_versions | `b5178ce03` |
| Preset categories, preset rows, New from selection | gpui-component `Accordion`, `ListItem`, `Button` | panel_frame_presets | `9987edbe6` |
| Review fixes: no bool in `ui::button` (callers chain `.disabled`), five copies of a dialog `fn button` folded into `ui::action`, Versions rows shared as `Rc<[VersionRow]>` instead of copied per frame; host-less `free_option`/`free_dropdown`/`free_menu`, menu rows with `.hint` and `.mark` | (ui.rs) | ui, dialog_batch_rename, dialog_branch, dialog_menu_input, dialog_sampled_color, dialog_version_compare, panel_versions, and 40 `ui::button` callers | `7b2cdb47d` |
| Layer-type, match and usage-kind menus; Find and Check designs close | gpui-component `PopupMenu`, `Button` | dialog_find, dialog_check_designs, panel_usage_chart | `eb4406827` |
| Video layer list | gpui-component `PopupMenu` (host-less) | panel_proto_media | `1987b6d75` |
| Getting started close, See all, search clear | gpui-component `Button` | home_projects | `378b40609` |
| Tool flyouts (icon, check, name, shortcut) and the caret | gpui-component `PopupMenu` (`ui::menu_above`, `.mark`, `.hint`), `Button` | toolbar | `a17b3518b` |
| Video seconds | Ely `Stepper` | panel_proto_media | `8ce2a769c` |
| Alignment and order buttons; Distribute and Boolean menus (ArrangePanelState and its Escape rung removed) | gpui-component `Button`, `PopupMenu` | panel_arrange, inspector | `823f21938` |
| Export, Import, File…, × and the export format menu | gpui-component `Button`, `PopupMenu` | dialog_variables | `1ef66046c` |
| Side by side / Overlay, ✕, Resolve change, Close | gpui-component `ButtonGroup`, `Button` | panel_dev_compare | `fd6d10884` |
| Variable collection picker | gpui-component `PopupMenu` | dialog_sampled_color | `6b469f237` |
| Add effect, open, On/Off, remove | gpui-component `Button` | panel_effects | `87bc73e61` |
| Library, variant, Find by drawing, Clear drawing, Download chips | gpui-component `Button` (selected) | panel_icons | `c57557b06` |
| Layers and preset export buttons (dead `enabled` bool removed), print options, × | gpui-component `Button`, `Checkbox` | dialog_export | `d5da81bc5` |
| Conflict Branch/Main picks; Side by side / Overlay | gpui-component `Radio`, `ButtonGroup` | dialog_branch | `1e58f395b` |
| Bulk close, bulk tabs, hidden/scope toggles | gpui-component `Button` (selected), `Checkbox` | panel_variables | `014ff4609` |
| Color profile, Check designs, open variables, grid Auto, layout link, Clip content | gpui-component `Button`, `Checkbox` | inspector | `471d6acf3` |
| Transition direction chips, small action buttons | gpui-component `Button` (selected) | panel_prototyping | `54d99a8b7` |
| Header ×/＋, Cancel/Delete/Save form buttons | gpui-component `Button` | panel_versions | `8068d1405` |
| Close, rotate, presets Reset/Save, gradient actions; paint-kind tabs | gpui-component `Button`, `ButtonGroup` | panel_colorpicker | `24fe5a239` (helper) |
| Bound-variable chip | gpui-component `Button` | panel_styles | `aab3043e8` (helper) |
| From/To version pickers (picker flag and option rows removed); changed-layer rows | gpui-component `PopupMenu`, `ListItem` | dialog_version_compare | `679a9a0be` (helper) |
| Open files rows | gpui-component `ListItem` | home | `038af27c9` (helper) |
| All folders breadcrumb, sort headers | gpui-component `Button` | home_projects | `f99d6718f` (helper) |
| Add topic | gpui-component `Button` | panel_mind_outline | `cef62674a` (helper) |
| Design-map toggle, scale chips | gpui-component `Button`, `ButtonGroup` | panel_assets | `3054221dc` (helper) |
| Axis reset; segmented rows, settings chip, family trigger, size presets, feature toggles | gpui-component `Button`, `ButtonGroup`, `Checkbox` | typography_axes, panel_typography | `ee0723f13`, `8a69e744c` (helper) |
| TextDraft fields: a11y (the pattern), Dev Mode notes/resources, prototyping, assets search, variables (search, picker search, value cells), versions form, scale, typography fields/spacing/axes/panel, export, paints, selection colors, stroke, styles, color picker | gpui-component `Input` (`ui::text_field`, which keeps focus away from the shell's shortcuts) | panel_a11y, panel_devmode, panel_prototyping, panel_assets, panel_variables, panel_versions, panel_scale, typography_*, panel_typography, panel_export, panel_paints, panel_selection_colors, panel_stroke, panel_styles, panel_colorpicker | `d1ba121fa`, `4edc74f5c`, `c0a999fe5`, `e355b05eb`, `a9682001c`, helpers `bee8a05de`…`fa7421b32` |
| Markdown source | gpui-component `Textarea` | panel_markdown | `4b361c0a7` |
| Inspector X/Y/W/H and spacing numbers | gpui-component `NumberInput` (`ui::text_field(..).on_step`) | inspector | `5ad1dba38` |
| Pure flex rows and columns (76 in 30 files) | swiftui-rs `HStack::overflow_visible`, `VStack::stretch` (added to the fork, `d99701d`) | 30 panels and dialogs | `fee403007`, `5eceb5d95` |

## Kept hand-drawn on purpose

- The canvas, its overlays and on-canvas bars (`engine/canvas/**`): drawn content, not widgets.
- The main and Inspector panel menus (`panel_menu`): the hover blend preview has no prebuilt equal.
- The Variables bind flow and alpha slider: a menu that opens a second menu, and a slider over a
  checkerboard.
- Rows of the layers tree, swatches, grids, tiles, template cards, contributor links and
  sortable table headers: content with drag, rename, selection or a link, not buttons.
- Chips and buttons whose look carries state (a pressed chip, an editing flag, a selected tab):
  converted only where the prebuilt component can show that state (`.selected`).
- Export's advanced options: checkboxes that must stay open while toggled, so not a menu.
- Containers with an id, handler or more styling stay divs (a stack has none of those), and so
  do plain rows that rely on stretch alignment (`HStack` has no stretch).

## To do

| File | What is still hand-drawn | Why it waits |
|---|---|---|
| present_chrome | device and scale menus | they sit on the presenter's Escape ladder (notice, menu, comment mode, presentation), which a test pins; a self-closing menu changes that order |
| typography_picker | font family list and filter menu | figcraft's spec, with tested arrow-key stepping and its own search field; gpui-component's searchable Select is the candidate |
| panel_versions | the timeline rows | Ely's Timeline is display-only; the rows rename, select and open menus |
| inspector, panel_variables, panel_colorpicker, panel_typography, panel_prototyping | remaining chips, steppers and rows (143 `cursor_pointer` left in app/src) | next passes, file by file |
| dialog_branch | the split rail and change rows | rows carry hover-to-highlight on the canvas; the rail is a discrete slider |
