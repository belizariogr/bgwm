# src/ — Application source

## Purpose

The `bgwm` crate: one background process with tray, hotkeys and window routing, plus the
settings window, which is the same executable started with `--settings`.

## Ownership

- Owns: the files directly in `src/` (`main.rs`, `app.rs`, `logging.rs`, `process_job.rs`,
  `single_instance.rs`, `font_icons.rs`, `lib.rs`) and the boundaries between modules.
- Does not own: what each module folder does (child docs below).

## Local Contracts

- `app.rs` (`BgwmApp`) is the only place that joins modules. Modules report events through a
  channel or a callback and never call each other's side effects.
- All window and workspace changes happen on the main thread. Hook callbacks only send events.
- `UserEvent` wakes the `winit` loop at once. `poll_background` also runs every 200 ms, for what
  Windows does not notify (theme, config file, tray retry, workspaces at startup, monitors and taskbar).
- Command line: `--settings`, `--release-hotkeys` (uninstaller), `--install-admin-task`,
  `--remove-admin-task`, `--from-admin-task`. Changing one means changing `installer/` too.
- Workspaces are 1-based everywhere outside `virtual_desktop`.

## Decisions

- **Settings in a separate process.** `eframe` and the tray each want their own event loop, and a
  closed settings window gives its memory back (inferred). The processes talk only through the files in
  `%USERPROFILE%\.config\bgwm`.
- **Job object for child processes** (`process_job.rs`). The settings window must not outlive
  BGWM. Breakaway is allowed so that an installer started by the updater survives.
- **Single instance by named mutex** (`Local\BGWM.SingleInstance`): one per session, released by
  Windows even after a crash.
- **App rules route only the first main window of a process.** Later windows stay where the user
  opens them. Windows that were already open when BGWM started are organized once, without
  switching unless the window has the focus.
- **Destroyed windows are tracked one by one.** Programs destroy helper windows while starting,
  which must not cancel the route of the main window.
- **Moving a window to its workspace is tried 5 times within about half a second.** Right after it
  appears, Windows may not know the window yet.
- **A switch is repeated within 400 ms if Windows undoes it** (`keep_last_switch`): with two quick
  switches, Windows may still be activating a window of the first workspace.
- **The first window of a program opened by hotkey is focused if it appears within 10 s**, as Windows
  does not always do it for a background process. Any newer hotkey cancels it.
- **Programs are started through Explorer when BGWM is elevated**, so they do not inherit
  administrator rights.
- **Log written by its own thread**, at most two files of 5 MB. It never delays the keyboard hook.
  Keys typed without Win and window titles are not logged, as they are private.

## Work Guidance

- No `unwrap()` in production paths. A failure of one feature is logged and the others go on.
- Keep decisions in pure functions and the Windows calls around them thin, so they can be tested.

## Verification

- `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace`
- `docs/testing.md` for anything that needs a real desktop.

## Child DOX Index

| Scope | Doc | Owns |
|---|---|---|
| `src/config/` | [`.dox/src/config/AGENTS.md`](config/AGENTS.md) | Config schema, validation, files |
| `src/hotkeys/` | [`.dox/src/hotkeys/AGENTS.md`](hotkeys/AGENTS.md) | Keyboard hook, registration, Win key |
| `src/virtual_desktop/` | [`.dox/src/virtual_desktop/AGENTS.md`](virtual_desktop/AGENTS.md) | Workspaces, focus, pop-up blocker |
| `src/window_tracking/` | [`.dox/src/window_tracking/AGENTS.md`](window_tracking/AGENTS.md) | What a main window is, window events |
| `src/tiling/` | [`.dox/src/tiling/AGENTS.md`](tiling/AGENTS.md) | Layout of tiled workspaces |
| `src/active_window/` | [`.dox/src/active_window/AGENTS.md`](active_window/AGENTS.md) | Border and focus that follows the mouse |
| `src/tray/` | [`.dox/src/tray/AGENTS.md`](tray/AGENTS.md) | Tray icon and menu |
| `src/settings/` | [`.dox/src/settings/AGENTS.md`](settings/AGENTS.md) | Settings window |
| `src/startup/` | [`.dox/src/startup/AGENTS.md`](startup/AGENTS.md) | Start with Windows, administrator task |
| `src/updater/` | [`.dox/src/updater/AGENTS.md`](updater/AGENTS.md) | Updates from GitHub releases |
