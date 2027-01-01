# src/settings/ — Settings window

## Purpose

The `egui` window, in its own process, where the user configures BGWM.

## Ownership

- `mod.rs`: the window, its tabs, theme and process handling.
- `executable_picker.rs`: choosing a program from open windows or a file.
- Does not own: what is valid (`src/config/`), applying it (`src/app.rs`).

## Local Contracts

- Tabs: General, Hotkeys, Key remaps, Tiling, App rules.
- Changes take effect with **Save & Apply**, which writes `config.json`. Adding and removing
  workspaces is immediate.
- UI text is in English. Workspaces are shown 1-based.
- Colors come from the constants at the top of `mod.rs`.
- Only one settings window: opening it again focuses the existing one.

## Decisions

- **Warnings in the header are short, and errors wrap.** A long warning once hid the tabs.
- **Own taskbar identity**, so that Windows does not show a stale icon after an update.
- **Windows asks for administrator permission once per choice**, not at every save.

- **The program picker offers the file name for tiling and the full path for app rules.** Store apps,
  such as WhatsApp, live in a folder that changes with every update.

- **All hotkeys that act on windows are in one section, Application hotkeys** (user), not one section for
  each. It lists `WindowCommand::ALL`.

- **Key remaps have their own tab and are one list, and an empty new key disables the key** (user). It also replaced the section
  for the Start menu hotkey.

- **All cards have the same margins, header height and row height, and tables fill the card** (user: they must be
  symmetric). Rejected: `egui::Grid`, as its stripes end where the contents do and wide contents widened the card.

## Work Guidance

- Build sections with `section_card` and tables with `table_row` and its cells. Widths come from
  `remaining_width`, and sizes from the constants at the top of `mod.rs`.

## Verification

- `docs/testing.md`, Settings. `run.bat settings` opens the window alone.

## Child DOX Index

_(none)_
