# src/config/ — Configuration

## Purpose

What the user can configure, and how it is validated and stored.

## Ownership

- Owns: `Config` and its parts, defaults, validation, executable matching, and the files
  `config.json` and `unavailable_hotkeys.json`.
- Does not own: `update_state.json` (`src/updater/`), `bgwm.log` (`src/logging.rs`).

## Local Contracts

- Files live in `%USERPROFILE%\.config\bgwm`.
- Workspace maps use the 1-based number as a string key.
- `validate` runs on load and on save. An invalid file is never written.
- No hotkey may be bound twice, across all kinds of hotkeys.
- New fields need `#[serde(default)]`, so that older files still load. `CONFIG_VERSION` changes
  only when an old file can no longer be read.

## Decisions

- **JSON in `%USERPROFILE%\.config\bgwm`**, moved there from the app data folder in 0.9.3.
- **The main process reloads when the file's modification time changes**, so the settings process
  needs no other channel to it.
- **`unavailable_hotkeys.json` goes the other way**: the main process writes it and the settings
  window shows it.
- **App rules match by full path or by file name.** A full path matches only that file, so two
  programs with the same name can have different rules. A name alone matches any folder.
- **A rule may have only a hotkey, only a workspace or only floating windows**, but not none of them.

- **Defaults of new window hotkeys are added when the file is loaded, unless the user already has that
  hotkey for something else.** It would fail the duplicate check, and the file would not load. An
  empty one was turned off and stays so.

## Work Guidance

- Add a round-trip or validation test with every new field.

## Verification

- `cargo test config`

## Child DOX Index

_(none)_
