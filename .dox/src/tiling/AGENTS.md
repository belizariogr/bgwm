# src/tiling/ — Tiled workspaces

## Purpose

Arranges the windows of a tiled workspace so that they share the screen.

## Ownership

- `layout.rs`: the tree of splits and where each window goes. Pure arithmetic.
- `mod.rs` (`Tiler`): which windows are tiled, and what dragging them does.
- `first_windows.rs`: programs of which only the first window of each process is tiled. Pure bookkeeping.
- `front.rs`: keeps floating windows in front of the tiled ones.
- `highlight.rs`: the border that shows where a dragged window will go.
- `window.rs`: the Windows calls that inspect and move windows.
- Does not own: which workspaces are tiled (`src/config/`), when to arrange (`src/app.rs`), window
  events (`src/window_tracking/`).

## Local Contracts

- Only the current workspace is arranged, each monitor on its own. The others are arranged when the
  user gets there.
- `arrange` can run at any time: windows already in place are not touched.
- Windows are never activated, except by the hotkeys that select one (`src/app.rs`). The stacking order only changes to keep floating windows in front.
- Tiled: main windows that can be resized. Everything else floats: fixed size dialogs, windows shown
  on every workspace, the BGWM settings window, and windows that Windows does not let BGWM move.

## Decisions

- **Each workspace is floating or tiled, and tiled is the default** (user), also for those that the user
  never configured before an update. It was floating at first, so that nothing changed by itself.
- **Fibonacci layout** (user): the first window takes the screen, the second the right half, the
  third the lower half of that column, and so on. It always continues towards the bottom right corner
  instead of turning in a spiral, so existing windows are only halved and never change sides.
- **Outer spacing around the block and inner spacing between windows** (user). One pair for all
  workspaces, 8 pixels by default and at most 100, in real pixels on every monitor, not scaled.
  Each takes at most a quarter of the length it is taken from, so that no tile disappears.
- **The layout is a tree of splits, one per workspace and monitor**, so that any block can be divided
  (user). A new window divides the last one, which gives the Fibonacci layout. A plain list of
  windows could only divide the last block.
- **A split made by dragging keeps the direction the user chose.** The others have the opposite of the split
  around them, so closing a window leaves them as if it had never been opened. Rejected: storing that
  a split is flipped, as its meaning changed when a window around it was minimized.
- **Resizing a tile with the mouse resizes its neighbors, during the drag** (user). Each split keeps the
  share of its first part, 10 to 90%. The dragged window is left to the user and goes to its exact
  place when released.
- **Closing a window removes its split, so the next one opens in the middle, and side by side if only
  one or none is left** (user). Hiding in the tray counts as closing, minimizing does not. Layouts also
  end when the workspace becomes floating, and are not saved to disk.
- **Neighbors follow at most every 15 ms**, or slow programs would fall behind the mouse.
- **Dropping a window onto another swaps the two** (user), chosen by the mouse position, as the window
  itself may cover several.
- **The swap already happens during the drag, and a border shows the slot where the window will go**
  (user). Places are fixed when the drag starts, and each step starts from the original layout, so
  passing over other windows leaves no trace. While a window is being moved
  nothing else is arranged.
- **The border is a window of BGWM** with the accent color, in front of everything and transparent to the
  mouse. It exists only during the drag, and not for a window alone in the workspace (user).
- **Dragging over another window swaps the two, unless the mouse is in the part of the block that
  divides it** (user). Between two windows dividing inverts their split.
  - Beside each other: the lower corner away from the dragged window, 25% of the height and half of the
    width. They end stacked, with the dragged one below.
  - One above the other: the two corners away from the dragged window, each 25% of the height and of
    the width. They end side by side, with the dragged one on that side.
  - Rejected by the user: half of the block, the first quarter and the whole lowest quarter when side by
    side, and the whole highest quarter when stacked, as they inverted when the user only wanted to swap.
- **Swapped windows keep their sizes** (user), in the direction of the split between them: moving is not
  resizing. In the other direction, and between monitors, each takes the size of its new place.
- **Windows of different monitors only swap**, as they have no split in common.
- **Moving changes two opposite edges, and resizing never does.** That tells them apart, as Windows
  sends the same events for both. The first step decides, as Windows may stretch a resized window to the
  full height on release.
- **A dropped window counts as on the monitor of its new place for up to a second**, and a resized one on
  its own, as windows are placed without waiting for them.
- **A window is asked again when its place changes, even if it is there**: a slow program may still have to
  follow the previous request.
- **New windows go last.** When a workspace is tiled for the first time, the last used goes first.
- **Minimized, maximized and full screen windows keep their place in the order.** The space of a
  minimized one is shared by the others. A maximized or full screen one is left alone until restored.
- **A window that is maximized when it opens is restored**, or it would never be tiled. For the first
  second that also covers programs that maximize themselves late.
- **The order belongs to the desktop's identifier, not its number**, so that moving or removing
  workspaces does not mix it up. It is not saved to disk, as window handles do not outlive a session.
- **A new window is placed before it is visible** (user: jumping into place after appearing is an
  unpleasant flicker). Programs create the window hidden, Explorer 100 to 300 ms before showing it,
  so it is moved when created and again if the program moves it. Hiding it instead is not possible:
  Windows denies `DWMWA_CLOAK` on windows of other programs.
- **The other windows make room only when the new one appears**, and at once. A hidden window may
  never appear.
- **Other changes are arranged 30 ms after the last event, and everything is checked again 250 ms
  later.** Switching sends many events, and some programs move their window right after showing it.
- **For programs chosen by the user, only the first window of each process is tiled** (user: a
  WhatsApp call opens a small window that must not take a tile). Another process of the same program
  has a first window of its own (user). A list of programs instead of a setting per workspace,
  as browsers and Explorer need all their windows tiled. It applies to every tiled workspace.
- **The first window stays the first while minimized, hidden in the tray or on another workspace**,
  and later ones float until closed, even if the first closes before. Windows already open when BGWM
  starts have no known order, so the largest counts as the first.
- **A hotkey switches the focused window between floating and tiled** (user). The choice lasts until the
  window closes, on every workspace, and wins over the list above.
- **An app rule can make all windows of a program float** (user). `Win+Shift+F` still tiles one of them.
  `Tiled` is the normal behavior and not a third state: it does not override the list above, and has no effect
  in floating workspaces.
- **A tile that starts to float goes to the middle of its monitor, with two thirds of each side**, or
  back to where it floated before. Left in its tile it would look as if nothing happened, above all
  when alone. Its original size is not known, as windows are placed before they are visible.
- **In a tiled workspace floating windows are always in front of tiled ones, even without the focus**
  (user). They are made always on top, as raising them again after each focus change would flicker.
  Dialogs of tiled windows count as floating, or one could stay hidden behind a floating window.
- **Not while a window is in full screen, nor for a floating window that is maximized or in full screen.**
  It would cover a video or a game, or hide all tiles.
- **Hotkeys select the nearest tile on one side** (user), with the same search as moving. From a floating
  window its middle counts, as it covers several tiles. Floating windows are not selected.
- **They are `Win+arrows`** (user). Snapping has no use in a tiled workspace, and floating ones keep it, as
  window hotkeys are off there (see `.dox/src/hotkeys/AGENTS.md`).
- **Hotkeys move a tile by swapping it with the nearest one on that side** (user), also of another
  monitor. Of several equally near, the one that shares most of the edge, then the first.
- **A hotkey flips the split closest to the window** (user). One whose other part is hidden is skipped.
- **One hotkey grows a tile and one shrinks it** (user), 5% at each press, only in the
  direction of the split closest to it: the width if side by side, the height if stacked. Rejected by
  the user: both at once.
- **Windows raised by BGWM carry a mark** (a window property), so that floating ones that are always on top by
  their own choice are left alone. Tiles are not: one on top would cover the floating windows when clicked.
  The mark must not be removed before the window is surely lowered, or it stays on top forever. It is undone when the window is tiled, in floating workspaces and when BGWM
  exits. After a crash the next BGWM finds the marks.
- **A window with a pending app rule waits**, so it is not tiled in a workspace it is about to leave.
- **Windows that run as administrator float if BGWM does not run as one.** Windows refuses to move
  them, and a tile for them would be a hole. Starting BGWM with Windows solves it.
- **The invisible resize border is measured per window**, as it differs between programs. Ignoring it
  leaves gaps.
- **Turning a workspace back to floating leaves the windows where they are.**

## Work Guidance

- Known limit: programs may refuse to become smaller than their minimum size and then cover a
  neighbor.
- Known limit: `Win+Left/Right` moves a tile without an event of its own, so it returns to its place
  only at the next change.
- Known limit: if the main window of a listed program is hidden or minimized when BGWM starts, it is
  not known yet, and the next window counts as the first.
- Known limit: a program that is busy until its window appears (e.g. Notepad) obeys a few
  milliseconds late, and one that opens maximized is restored after appearing.

## Verification

- `cargo test tiling`
- `cargo test --lib places_a_real -- --ignored` shows a window for a moment.
- `docs/testing.md`, Tiling.

## Child DOX Index

_(none)_
