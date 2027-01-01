# explorer_hook/ — Library loaded into Explorer

## Purpose

`bgwm_explorer_hook.dll` stops the Windows 11 pop-up with the workspace name.

## Ownership

- Owns: the code that runs inside Explorer.
- Does not own: loading it and watching for crashes (`src/virtual_desktop/switch_popup.rs`).

## Local Contracts

- Nothing here may panic, block or allocate for long: it runs in Explorer.
- `GetCurrentDesktopName` fails only for `twinui.dll`. It must be an error: a null or empty name
  crashes Explorer.
- The original function is put back when the library is unloaded.
- The version in `Cargo.toml` follows the main crate.

## Decisions

- **Make the name request fail instead of hiding the pop-up window.** That window is shared with
  volume and brightness, so hiding it breaks or delays those.
- **Loaded with `SetWindowsHookExW`**, so that Windows unloads it even if BGWM crashes.
- **Nothing is replaced if Windows changes the interface**, as its identifier changes with it.

## Work Guidance

- After any change, look for Explorer crashes in Event Viewer: it restarts by itself and a crash is
  easy to miss.

## Verification

- `docs/testing.md`, Workspace pop-up.

## Child DOX Index

_(none)_
