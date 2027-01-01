# src/tray/ — Tray icon and menu

## Purpose

Shows the current workspace and lets the user switch, add and remove workspaces.

## Ownership

- `mod.rs`: icon, menu and menu ids. `icons.rs`: drawing.
- Does not own: the Font Awesome data (`src/font_icons.rs`), menu actions (`src/app.rs`).

## Local Contracts

- The icon is a number in a rounded square, from `assets/tray/ref`, or the icon chosen by the user.
- Colors follow the Windows system theme, not the app theme.

## Decisions

- **Nothing is created before the taskbar accepts icons.** At sign-in BGWM may start before it.
  `TrayIconBuilder::build` leaks its window on failure, which later added a second icon. A hidden
  test icon finds out first, and `app.rs` tries again every second.
- **The menu is rebuilt outside menu events**, so that it does not change while handling a click
  (inferred).
- **Font Awesome glyphs are addressed by codepoint.** Neither `ab_glyph` nor `egui` does ligatures.

## Work Guidance

## Verification

- `cargo test tray`; `docs/testing.md`, Tray.

## Child DOX Index

_(none)_
