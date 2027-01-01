# assets/ — Images and fonts

## Purpose

App icon, tray digits and Font Awesome fonts.

## Ownership

- `icon/bgwm.svg` is the source of `icon/bgwm.ico` (`tools/generate-app-icon.mjs`).
- `tray/ref/` holds the digits and frame of the tray icon.
- `fonts/` holds Font Awesome 6 Free, with a `.codepoints` list per style.

## Local Contracts

- The fonts are compiled into the executable. `tray/ref` is installed next to it.

## Decisions

- **Font Awesome replaced the Material font** for workspace icons.

## Work Guidance

- Never edit `bgwm.ico` by hand. Change the SVG and run
  `npm run generate-app-icon` in `tools/`.

## Verification

- `cargo test tray`

## Child DOX Index

_(none)_
