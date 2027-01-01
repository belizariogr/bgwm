# Tiling: plan for the next steps

Everything needed to continue Phase 8 of the roadmap in `AGENTS.md`. Delete each step from this file
when it is done; its decisions then belong in `.dox/src/tiling/AGENTS.md`.

## How to work

1. Read `AGENTS.md` and the DOX chain of the folders you touch, above all
   `.dox/src/tiling/AGENTS.md`.
2. Implement **one step**, with tests, docs and its items in `docs/testing.md`.
3. Run the checks, tick the step in `AGENTS.md` and commit.
4. Let the user test it. Start the next step only after they approve.

Do not push, merge into `main` or change the version unless asked: a new version on `main` publishes
a release.

## State

Branch `t3/tiling-workspace-manager`. Step 1 is done and approved by the user: floating or tiled per
workspace, Fibonacci layout, windows placed before they are visible.

| To change | Look at |
|---|---|
| Size and position of tiles | `src/tiling/layout.rs`, `fibonacci` |
| Which windows are tiled, and their order | `src/tiling/mod.rs`, `Tiler::arrange` and `Tiler::prepare` |
| Moving a window | `src/tiling/window.rs`, `place` |
| When to arrange | `src/app.rs`, `schedule_tiling`, `schedule_tiling_now`, `poll_tiling` |
| Window events | `src/window_tracking/watcher.rs` |
| Hotkey actions | `HotkeyAction` in `src/hotkeys/registry.rs`; `hotkey_bindings` and `handle_hotkey` in `src/app.rs` |
| Settings screen | `src/settings/mod.rs`, `draw_tiling_tab` |

`prepare` and `arrange` must compute the same place for a new window, or it jumps after appearing. The
user rejected that flicker.

## Steps

"Required" comes from the user. "Suggested" is open: decide, and record it in DOX.

### Step 2: spacing

- Required: outer spacing, around the whole block, and inner spacing, between windows. Both are
  configurable.
- Suggested: two numbers in pixels in the Tiling tab, for all workspaces, 8 by default. Shrink the
  work area by the outer one, and leave the inner one between the halves of each split. Test sizes
  that do not fit.

### Step 3: hotkey list, and floating or tiled per window

- Required: a list of window hotkeys that come with defaults and can be changed. Steps 5 and 7 add to
  it. The first one switches the focused window between floating and tiled.
- Suggested: one config map from action to hotkey, included in the duplicate check of
  `Config::validate`. Old config files must still load: a new default must not clash with a hotkey the
  user already has. Keep the choice per window in `Tiler`, until the window closes. It wins
  over the "Tile only the first window" list (`first_windows.rs`).
- The parser has no `+`, `-` or other punctuation keys yet (`token_to_vk` in `src/hotkeys/parser.rs`).

### Step 4: floating windows in front

- Required: in a tiled workspace, floating windows always stay in front of tiled ones, even without the
  focus.
- Suggested: make them topmost (`HWND_TOPMOST`) and undo it when they are tiled, when the workspace
  becomes floating and when BGWM exits. Leave windows that were already topmost alone. Decide what
  happens while another window is in full screen.
- `focus.rs` restores the focus to the first window in the stacking order, so check switching between
  workspaces with a topmost window.

### Step 5: move with hotkeys

- Required: hotkeys that move the focused window to another place in the layout.
- Suggested: one per direction, swapping with the nearest tile on that side of the same monitor. Keep
  the search for the neighbor pure, in `layout.rs`.

### Step 6: move with the mouse

- Required: dragging a window onto another swaps the two.
- Suggested: on `EVENT_SYSTEM_MOVESIZEEND`, find the tile under the cursor. Today every drag ends with
  the window back in its place. Tell a drag from a resize, which must not swap. Do not arrange
  while a drag is going on, which needs `EVENT_SYSTEM_MOVESIZESTART`.

### Step 7: resize with hotkeys

- Required: hotkeys to grow and shrink windows.
- Suggested: give each split a ratio, 50% by default, with limits, per workspace and monitor.
  `fibonacci` then takes the ratios. Decide what they become when windows open and close, and
  whether resizing with the mouse changes them too.

## Building

With Rust and the MSVC tools, use the commands in `AGENTS.md`. Without them, a portable setup works and
installs nothing:

1. `rustup-init.exe` for `x86_64-pc-windows-gnu`, with `CARGO_HOME` and `RUSTUP_HOME` in a temporary
   folder, `--no-modify-path`, and the components rustfmt and clippy.
2. [w64devkit](https://github.com/skeeto/w64devkit/releases) on `PATH`, plus an empty `libgcc_eh.a`
   (`ar rcs libgcc_eh.a`) in the folder of its `libgcc.a`.
3. `RUSTUP_TOOLCHAIN=stable-x86_64-pc-windows-gnu`, as `rust-toolchain.toml` asks for MSVC.

Recent clippy versions report three lints in code older than this work: `float_literal_f32_fallback`,
`clippy::chunks_exact_to_as_chunks` and `clippy::needless_borrow`. Allow them on the command line.

## Running it for the user

If "Start BGWM when Windows starts" is on, BGWM runs as administrator through the scheduled task
`BGWM`, and only the task can close it:

1. Find the executable the task opens: `schtasks /query /tn BGWM /xml`.
2. Keep a copy of it, then `schtasks /end /tn BGWM`.
3. Replace `bgwm.exe`, and `bgwm_explorer_hook.dll` only if `explorer_hook/` changed.
4. `schtasks /run /tn BGWM`, then read `%USERPROFILE%\.config\bgwm\bgwm.log`.

Do not start a copy from another folder with the user's config: it changes their startup entries.
