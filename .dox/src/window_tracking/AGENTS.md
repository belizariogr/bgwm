# src/window_tracking/ — Windows of other programs

## Purpose

Decides what counts as the main window of a program, finds which program owns it, and reports
windows that appear and go away.

## Ownership

- `mod.rs`: main window test, enumeration, process path, elevation.
- `watcher.rs`: WinEvent hooks on their own thread.
- Does not own: what happens to a window (`src/app.rs`).

## Local Contracts

- Main window: visible, no owner, not a tool window, not a popup without caption, at least
  100x100, not part of the shell.
- The callback filters and sends. It never moves windows or waits.

## Decisions

- **WinEvent hooks out of context.** No library is loaded into other programs, and elevated ones
  are reported too (inferred).
- **Destroyed windows are reported whether main or not**, because a destroyed window can no longer
  be inspected.

## Work Guidance

- Windows sends the same events for carets, scroll bars and child windows. Check the object id
  first, as it is the cheapest test.

## Verification

- `cargo test window_tracking`; `docs/testing.md`, App rules.

## Child DOX Index

_(none)_
