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
  100x100, not part of the shell. A minimized window is smaller than that, so it only counts when a launch
  hotkey looks for the program.
- Full screen: covers the monitor without a resize border outside it. Maximized windows and tiles on a
  monitor without a taskbar cover it too, but have that border.
- The callback filters and sends. It never moves windows or waits.

## Decisions

- **WinEvent hooks out of context.** No library is loaded into other programs, and elevated ones
  are reported too (inferred).
- **Destroyed windows are reported whether main or not**, because a destroyed window can no longer
  be inspected.

- **Each event wakes the main loop, except destroyed windows.** Those are too frequent, as child
  windows count, and a shown window is hidden first, which does wake it.
- **Maximizing, full screen and restoring are found through location changes**, as they have no event of
  their own. Location changes come in large numbers, so the callback only compares flags and sizes.

- **Steps of a movement are reported only between the start and the end of a drag by the user.** Drags
  with the Win key send the same events from `src/hotkeys/window_drag.rs`.

## Work Guidance

- Windows sends the same events for carets, scroll bars and child windows. Check the object id
  first, as it is the cheapest test.

## Verification

- `cargo test window_tracking`
- `cargo test --lib reports_a_real -- --ignored` shows a window for a moment.
- `docs/testing.md`, App rules.

## Child DOX Index

_(none)_
