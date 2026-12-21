# UI swap tracker

Live record of the hand-drawn components replaced by prebuilt ones (plan: `09-ui-adoption-plan.md`).
Libraries: gpui-component (`gpui_component`, via the wrappers in `app/src/engine/ui.rs`), Ely
(`ely_core`), swiftui-rs (`swiftui_rs`). Every swap is its own commit on `ui/gpui-0.3`.

Line count since the GPUI 0.3 move (`78c0eb11b`), `app/src` only:

| At | All of app/src | Swap commits alone | Hand-drawn clickables (`cursor_pointer`) |
|---|---|---|---|
| `07843599a` | +3,574 / −6,062 (net −2,488) | +2,951 / −5,646 (net −2,695) | |
| `9987edbe6` | +4,221 / −7,361 (net −3,140) | +3,599 / −6,946 (net −3,347) | 347 → 231 |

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
- Rows that hold a hand-drawn absolute menu are not swiftui-rs stacks: an `HStack` clips its
  overflow.

## To do

| File | What is still hand-drawn | Why it waits |
|---|---|---|
| toolbar | tool flyouts (icon, check, name, shortcut) | needs a menu row with an icon and a shortcut hint; the toolbar is high-coupling |
| present_chrome | device and scale menus | the chrome is host-less (a callback sink); needs a menu that does not need a `Context<T>` |
| typography_picker | font family list | a searchable popover; gpui-component's searchable Select is the candidate |
| panel_devmode | annotation and resource buttons | their look follows the editing flag |
| dialog_find, dialog_check_designs, panel_usage_chart, panel_proto_media | kind/match/usage chips | pressed-state chips; a ButtonGroup or `.selected` button fits |
| home | getting-started close, see all, search clear | small buttons with a different selector shape |
| swiftui-rs | more layouts | only where a row holds no hand-drawn absolute menu |
