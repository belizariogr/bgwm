# src/active_window/ — The window that has the focus

## Purpose

Draws a border around the active window and, if the user wants, activates the window that the mouse enters.

## Ownership

- `mod.rs` (`ActiveWindow`): the thread, its events and timers.
- `border.rs`: where the border goes and how it is drawn.
- `hover.rs`: when the mouse has entered a window.
- Does not own: the border that shows where a dragged window will go (`src/tiling/highlight.rs`).

## Local Contracts

- Both features are off by default (user decides color and width). The thread and its hooks exist only
  while one is on.
- The border never gets the focus or the mouse.
- `hover.rs` activates windows from this thread, an exception to the rule that the main thread does it.

## Decisions

- **A window of our own instead of the border color of Windows 11**, which has no width (user wants to
  choose it) and does not exist in Windows 10.
- **The border goes outside the window**, so it covers no content, except where it would leave the screen.
  A maximized window gets it inside. In full screen there is none.
- **It is right in front of the active window, not always on top**, so that what covers the window also
  covers its border. Windows silently ignores a background program that wants to go to the top, as for
  floating windows, and then the border goes right behind the window. Simulated input hides this in tests.
  Windows reports no changes of the stacking order, so it is checked for 400 ms after
  the last event.
- **The first pixel covers the line that Windows draws along the edge of each window, and the others go
  outside** (user). Next to that line the border looked detached. In Windows 11 the line also gets our
  color while the window is active, as it stays visible when the border is behind.
- **Width in real pixels**, as the spacing of tiles.
- **Own thread**, or the border falls behind a moving window while the main thread is busy.
- **The mouse activates a window only by entering it.** With `SPI_SETACTIVEWINDOWTRACKING` of Windows any
  movement does, which would undo `Win+arrows`, and the setting would stay on if BGWM ended
  unexpectedly.
- **Cursor events instead of a mouse hook**, which would delay every movement of the mouse.
- **The mouse must stay in the window for 40 to 80 ms**, so that windows on the way are not activated.
- **Nothing is activated while a button is held, a menu or the Start menu is open, or the active window is
  in full screen.** Menus would close on the way to them, and games minimize.
- Known limit: Windows brings an activated window to the front, so floating windows that overlap change
  places.

## Work Guidance

- Live tests take over mouse and keyboard: ask the user first.

## Verification

- `cargo test active_window`; `docs/testing.md`, Active window.

## Child DOX Index

_(none)_
