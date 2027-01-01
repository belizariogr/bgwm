# src/virtual_desktop/ — Workspaces

## Purpose

Everything BGWM asks of Windows virtual desktops, behind 1-based numbers.

## Ownership

- `mod.rs`: count, current, switch, move, add, remove and change events, on top of `winvd`.
- `focus.rs`: activating windows, and restoring the focus after a switch.
- `switch_popup.rs`: loads `explorer_hook` into Explorer (see `.dox/explorer_hook/AGENTS.md`).

## Local Contracts

- Only this module converts to the 0-based numbers of the API.
- At most 15 workspaces (`MAX_WORKSPACES`). The last one cannot be removed.
- Functions return `VirtualDesktopError`; the caller decides what to log.

## Decisions

- **`winvd` instead of our own COM code.** Switching uses undocumented interfaces that change with
  Windows builds, and the crate follows them (inferred).
- **At startup the workspaces are read every second, until 30 s after the first answer**
  (`poll_workspaces_at_startup` in `app.rs`). At sign-in BGWM starts before Explorer knows them, and no
  event tells when it does. Guessing a number left the tray menu with 4 workspaces out of 11.
- **The focus is restored 50 ms after a switch, and only if Windows did not do it.** The window
  chosen is the first in the stacking order, which is the last used. An always-on-top window comes
  before it, so the active window is checked first.
- **A switch made to reach a window activates that window, not the last used one.** A window of another
  workspace is hidden and cannot be activated before the switch, and may stay hidden for a moment
  after it, so activation is tried up to 6 times.
- **Cloaked windows do not count as visible.** Suspended Store apps keep a window that reports
  itself as visible.
- **The pop-up blocker is opt-in and turns itself off if Explorer crashes**, as it runs inside
  Explorer and a Windows update may break it.

## Work Guidance

- Ask Windows for the current workspace when it matters. The number kept by `app.rs` lags behind
  while notifications are on their way.

## Verification

- `docs/testing.md`: Hotkeys and Workspace pop-up.

## Child DOX Index

_(none)_
