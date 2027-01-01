# BGWM — Better Windows Workspaces Manager

Windows-only desktop utility written in **Rust** for fast virtual-desktop (workspace) switching, window routing, and system-tray control.

## Overview

BGWM enhances Windows virtual desktops (workspaces) with configurable global hotkeys, a system-tray indicator, per-app workspace assignment, and window-to-workspace moves. The app must feel instant: prefer native Windows APIs and low-level hooks over polling or heavy abstractions.

**Platform:** Windows 10/11 only  
**Language:** Rust (edition 2021+)  
**Runtime:** Single background process with system-tray UI and a settings window

---

## Core Features

### 1. Workspace switch hotkeys

- User-defined hotkeys to switch quickly between Windows virtual desktops.
- Hotkeys may include the **Windows (Super) key**.
- **Super-key behavior:**
  - When a registered hotkey uses Super (e.g. `Win+E`), only that combo is intercepted; the default OS action for that combo is suppressed (Explorer does not open).
  - Pressing **Super alone** must still open the Start menu normally, unless the user chose another hotkey
    for that (`start_menu_hotkey`, off by default). Then Super alone does nothing.
  - BGWM hotkeys always win over any other owner (Explorer, games, virtual machines), including programs that ask for them later. Never close or restart another program, Explorer included, to get a hotkey.
  - Implement via a low-level keyboard hook (`src/hotkeys/hook.rs`), reinstalled every second so it stays in front of other hooks.
  - While any hotkey uses Win, the hook keeps the physical Win key from Windows. Never open and close the Start menu to hide a problem: it flashes on screen.
  - Win combos that are not ours are sent as one complete synthetic combo, never leaving Win pressed: that led to a stuck Win key. Anti-cheat software can drop synthetic input silently, so `src/hotkeys/win_key.rs` checks that it arrived and has replacements.
  - Only an elevated BGWM can block every hotkey while an elevated window is focused; `src/startup/admin.rs` offers it through a scheduled task.
  - Also register the combos with `RegisterHotKey`: hooks receive nothing while an elevated window is focused. Keys used by Explorer are freed for the next sign-in through its `DisabledHotkeys` setting (`src/hotkeys/explorer_keys.rs`).
  - Take care to not lock Win hotkey.

### 2. Tray icon and App Icon — current workspace indicator

- Show a system-tray icon reflecting the **active workspace index**.
- Visual: a **number inside a rounded square** (e.g. workspace 3 → `3` in a rounded rect).
- Update immediately on workspace change (listen for desktop switch events, not periodic polling).
- Use the assets/tray/ref to get the numbers to show witch Workspace is currently being displayed. 
- The app icon is saved in SVG format on assets/icon/bgwm.svg.

### 3. Tray context menu

- Right-click tray icon → menu listing all workspaces.
- Selecting an item switches to that workspace.
- Optional: show current workspace with a checkmark or highlight.

### 4. Settings — hotkey configuration

- Settings UI reads the **current number of virtual desktops** from Windows.
- For each workspace, allow the user to assign a **switch-to** hotkey.
- Persist bindings to disk (e.g. JSON or TOML under `%APPDATA%` or `%LOCALAPPDATA%`).
- Re-register hotkeys when desktop count or bindings change.

### 5. Settings — app-to-workspace rules

- Separate tab/screen to map **executables** to target workspaces.
- Example: `chrome.exe` → always Workspace 1.
- **On launch behavior:** when a configured app’s **main window** appears:
  1. Move that window to the configured workspace.
  2. Switch to that workspace so the user sees the new window.
- Detect new windows via WinEvent hooks (`SetWinEventHook`) or equivalent; match by process executable path/name.

### 6. Move focused window to workspace hotkeys

- Hotkeys to move the **currently focused window** to a given workspace and **activate that workspace**.
- Example: `Win+Shift+6` → move focused window to Workspace 6 and switch to Workspace 6.
- Use Windows virtual-desktop APIs (e.g. `IVirtualDesktopManager`, `IVirtualDesktop`, or documented/undocumented interfaces as needed) for move + switch.

### Workspace name pop-up

- Windows 11 shows the workspace name on every switch: `CAudioFlyoutController::VirtualDesktopSwitched` in `twinui.dll` (Explorer), with no setting. It shares its window with volume and brightness, so hiding that window breaks or delays those.
- Opt-in (`hide_switch_popup`): `src/virtual_desktop/switch_popup.rs` loads `explorer_hook/` into Explorer with `SetWindowsHookExW`. It makes `IVirtualDesktopAccessibility::GetCurrentDesktopName` fail for `twinui.dll` only. It must be an error: a null or empty name crashes Explorer.
- After any change there, check Event Viewer for Explorer crashes: Explorer restarts by itself and a crash is easy to miss.

### 7. Performance and Windows integration

- Prefer **Windows APIs and hooks** over timers/polling:
  - Low-level keyboard hook plus `RegisterHotKey` for hotkeys (see section 1).
  - Virtual desktop COM interfaces / `VirtualDesktopAccessor`-style patterns if stable.
  - WinEvent hooks for window creation/focus.
- Minimize allocations on hot paths; keep hook callbacks short (defer work to a channel/thread).
- Fail gracefully when APIs are unavailable (log + user-visible error in settings).

### 8. Code quality

- Idiomatic Rust: clear module boundaries, `Result` for errors, no `unwrap()` in production paths.
- Separate concerns: `hotkeys`, `virtual_desktop`, `tray`, `settings`, `config`, `window_tracking`.
- Document non-obvious Windows API usage and safety assumptions (`unsafe` blocks small and commented).
- Use `clippy` and `rustfmt`; keep public APIs typed and testable where possible.

### 9. Tests

- **Unit tests:** config load/save, hotkey parsing/serialization, rule matching (executable → workspace).
- **Integration tests:** mock or stub Windows layers where feasible; test pure logic without HWND.
- **Manual / E2E checklist:** document in README or `docs/testing.md` for tray, hooks, and desktop APIs (hard to automate in CI without Windows runners).
- Run `cargo test` in CI on `windows-latest` when GitHub Actions is added.

### 10. Roadmap (agent tracking)

Update checkboxes as work completes. Do not mark done without implemented, reviewable code.

#### Phase 0 — Project scaffold

- [x] Initialize Cargo workspace/binary (`bgwm` crate)
- [x] Add `README.md` with build/run instructions
- [x] Pin Rust toolchain (`rust-toolchain.toml`) and Windows target
- [x] CI: `cargo fmt --check`, `clippy`, `test` on Windows

#### Phase 1 — Configuration and persistence

- [x] Config schema: workspace hotkeys, move-window hotkeys, app rules
- [x] Load/save config from user app data directory
- [x] Unit tests for config round-trip and validation

#### Phase 2 — Virtual desktop abstraction

- [x] Detect workspace count and current index
- [x] Switch to workspace by index
- [x] Move window to workspace by index
- [x] Subscribe to desktop change notifications (tray updates)

#### Phase 3 — Global hotkeys

- [x] Hotkey registration and parsing (including Super)
- [x] Hook + `RegisterHotKey` engine: override any other owner, Super alone untouched
- [x] Wire switch-workspace and move-window actions
- [x] Tests for hotkey string parse/normalize

#### Phase 4 — System tray

- [x] Tray icon with dynamic workspace number (rounded square asset or programmatic)
- [x] Context menu: list workspaces and switch
- [x] Reflect current workspace on change

#### Phase 5 — Settings UI

- [x] Window with tabs: **Hotkeys** and **App rules**
- [x] Hotkeys tab: enumerate desktops, assign per-workspace switch/move bindings
- [x] App rules tab: add/remove executable → workspace mappings
- [x] Apply/reload hotkeys without full restart where possible

#### Phase 6 — App launch routing

- [x] WinEvent (or equivalent) for new main windows
- [x] Match process executable against rules
- [x] Move window + switch workspace on match
- [x] Tests for rule matching logic

#### Phase 7 — Polish and release

- [x] Logging (e.g. `tracing`) and error surfaces in UI
- [x] Installer or portable build notes
- [x] Performance pass on hook callbacks
- [ ] Full manual test pass on Windows 10 and 11

#### Phase 8 — Tiling

Each step is committed and tested by the user before the next one starts. Details: `docs/tiling-plan.md`.

- [x] Step 1: each workspace is floating or tiled; tiled windows are arranged in the Fibonacci layout
- [x] Step 2: outer spacing (around the block) and inner spacing (between windows)
- [x] Step 2b: resizing a tiled window with the mouse resizes its neighbors
- [x] Step 3: dragging a window onto another swaps them
- [x] Step 3b: dragging a window over a far corner of another divides that one
- [x] Step 4: list of window hotkeys with defaults; first one switches a window between floating and tiled
- [x] Step 5: hotkeys to move a window to another place in the layout and to flip its split
- [x] Step 6: floating windows always in front of tiled ones, even without the focus
- [x] Step 7: hotkeys to grow and shrink windows
- [x] Step 8: hotkeys to select the window to the left, right, above or below
- [x] Border around the active window, with color and width, and focus that follows the mouse

---

## Suggested Architecture

```
bgwm/
├── src/
│   ├── main.rs              # Entry, tokio/async or message loop as needed
│   ├── config/              # Schema, load, save
│   ├── hotkeys/             # Keyboard hook, registration, freeing keys used by Explorer
│   ├── virtual_desktop/     # COM/API wrapper, switch, move, events
│   ├── window_tracking/     # Focus, WinEvent, executable resolution
│   ├── tiling/              # Layout of tiled workspaces
│   ├── active_window/       # Border around the active window, focus that follows the mouse
│   ├── tray/                # Icon, menu, workspace badge
│   └── settings/            # UI (e.g. egui, slint, or native Win32)
├── explorer_hook/           # Library loaded into Explorer to stop the workspace name pop-up
├── assets/                  # Tray icon templates if not drawn in code
├── tests/                   # Integration tests
├── .dox/                    # Contracts and decisions of each folder
└── AGENTS.md                # This file
```

**Likely dependencies (evaluate and adjust):**


| Area              | Crates / APIs                                             |
| ----------------- | --------------------------------------------------------- |
| Windows FFI       | `windows` crate                                           |
| Tray              | `tray-icon`, or raw `Shell_NotifyIcon`                    |
| UI                | `egui` + `eframe`, or `windows-rs` dialogs for minimal UI |
| Config            | `serde`, `serde_json` or `toml`                           |
| Logging           | `tracing`, `tracing-subscriber`                           |
| Async / threading | `crossbeam-channel` for hook → worker messages            |


Avoid unnecessary async runtime if a single-threaded Win32 message loop suffices.

---

## Build Requirements

### Toolchain

- **Rust:** stable (1.75+ recommended), via [rustup](https://rustup.rs/)
- **Target:** `x86_64-pc-windows-msvc` (default on Windows)

```powershell
rustup default stable
rustup target add x86_64-pc-windows-msvc
```

### Build

```powershell
cargo build --release
cargo test
cargo clippy -- -D warnings
```

### Optional (agents may install if missing)

- **Visual Studio Build Tools** with “Desktop development with C++” (MSVC linker)
- **WebView2** runtime if the settings UI uses it (some GUI stacks require it)

Verify build after adding dependencies:

```powershell
cargo check
cargo test
```

---

## Agent Guidelines

1. **Read the roadmap** before starting work; pick the next unchecked phase or task.
2. **Update roadmap checkboxes** in this file when completing a task (one PR/commit scope per logical item when possible).
3. **Windows-only:** do not add cross-platform abstractions unless they simplify testing of pure logic.
4. **Super key:** always verify alone vs combo behavior manually after hotkey changes.
5. **Hooks:** keep callback bodies minimal; post events to the main loop via channel.
6. **Tests:** add unit tests with each feature; run `cargo test` before marking roadmap items done.
7. **Secrets:** never commit user config from local machines; use `.gitignore` for `%APPDATA%` copies if synced locally.
8. **Commits:** small, focused messages; reference roadmap phase when relevant.

---

## Key Behavioral Examples


| Action                           | Expected behavior                                                      |
| -------------------------------- | ---------------------------------------------------------------------- |
| `Win+2` (configured)             | Switch to Workspace 2; Start menu does not open                        |
| `Win` alone                      | Start menu opens (not intercepted)                                     |
| `Win+E` (not configured)         | Default OS behavior (Explorer)                                         |
| `Win+E` (registered to switch)   | Switch workspace; Explorer does not open                               |
| Launch `chrome.exe` (rule: WS 1) | Main window moves to WS 1; desktop switches to WS 1                    |
| `Win+Shift+6` (move binding)     | Focused window → WS 6; activate WS 6                                   |
| Tray shows `4`                   | User is on Workspace 4 (1-based or 0-based — pick one, document in UI) |


Document index base (0 vs 1) in UI labels consistently.

---

## References

- [Virtual desktops on Windows](https://learn.microsoft.com/en-us/windows/win32/taskbar/virtual-desktops)
- [Low-level keyboard hooks](https://learn.microsoft.com/en-us/windows//previous-versions/windows/desktop/legacy/ms644985(v=vs.85))
- [SetWinEventHook](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook)
- Community: Virtual Desktop Accessor patterns (use with care; prefer documented APIs when possible)

---

## Glossary

- **Workspace:** Windows virtual desktop (not VS Code / IDE workspace).
- **Super / Win key:** Left or right Windows logo key.
- **Main window:** Primary top-level HWND for an app (exclude tooltips, splash-only windows where detectable).


---

# DOX framework

Decisions and contracts are recorded in a hierarchy of `AGENTS.md` files. Follow it in every edit.

## .dox storage

Child docs live under `.dox/`, mirroring the folder they govern. Only this root file stays outside.

| Scope | Doc path |
|---|---|
| Repository root | `AGENTS.md` |
| `src/` | `.dox/src/AGENTS.md` |
| `src/hotkeys/` | `.dox/src/hotkeys/AGENTS.md` |

- Never create `AGENTS.md` beside source files.
- When a folder is created, moved or deleted, do the same to its doc and to the parent's index.

## Read before editing

1. Read this file and list the files you expect to touch.
2. For each one, read every `.dox/<path>/AGENTS.md` from the root down to its folder.
3. The closest doc rules local details, but may not weaken this file.
4. If a folder that is a lasting boundary has no doc, create it.

Do not rely on memory: read the chain again in every session.

## Update after editing

Every meaningful change ends with a DOX pass. Update the closest doc when a change affects:

- purpose, ownership, contracts, workflow, inputs, outputs or side effects
- a decision: one taken by the user, or a choice between real alternatives
- user preferences
- the docs themselves, including the parent's index

Small edits that change none of these may leave the docs as they are.

## Doc shape

Sections, in this order: Purpose, Ownership, Local Contracts, Decisions, Work Guidance,
Verification, Child DOX Index. Leave a section empty if there is nothing to say yet.

**Decisions** holds what was decided and why, so that nobody undoes it by accident:

- One bullet each: the decision in bold, then the reason and the rejected alternative if there was one.
- Write `(user)` after a decision the user took, and `(inferred)` after a reason deduced from the code.
- When a decision changes, rewrite its bullet. Git keeps the history.

## Style

- English, concise and current. Stable contracts, not a diary.
- Broad rules in parent docs, details in child docs, nothing twice.
- Delete stale notes.

## Closeout

1. Check the changed paths against their DOX chain and update docs and indexes.
2. Run the checks in Build Requirements.
3. Say which docs were left unchanged on purpose and why.

## User preferences

Record lasting preferences here or in the closest child doc.

- Large features are split into roadmap steps. Implement and commit one step, then wait for the user
  to test it before starting the next.

## Child DOX Index

| Scope | Doc | Owns |
|---|---|---|
| `src/` | [`.dox/src/AGENTS.md`](.dox/src/AGENTS.md) | The application and its modules |
| `explorer_hook/` | [`.dox/explorer_hook/AGENTS.md`](.dox/explorer_hook/AGENTS.md) | Library loaded into Explorer |
| `installer/` | [`.dox/installer/AGENTS.md`](.dox/installer/AGENTS.md) | Inno Setup installer |
| `.github/` | [`.dox/.github/AGENTS.md`](.dox/.github/AGENTS.md) | Release workflow |
| `docs/` | [`.dox/docs/AGENTS.md`](.dox/docs/AGENTS.md) | Manual test checklist |
| `assets/` | [`.dox/assets/AGENTS.md`](.dox/assets/AGENTS.md) | Icons, tray digits, fonts |

`.cargo/config.toml` links the C runtime statically: without it, releases do not open on a Windows
without the Visual C++ runtime. `tests/` and `tools/` need no doc of their own.
