# BGWM — Better Windows Workspaces Manager

A fast, Windows-only desktop utility written in **Rust** for virtual desktop (workspace) management: global hotkeys, system-tray control, per-app routing, and window moves.

## Features

- **Workspace hotkeys** — Switch between Windows virtual desktops with custom bindings, including the **Win (Super)** key.
- **Smart Win-key handling** — Registered combos (e.g. `Win+2`) override the OS default; pressing **Win alone** still opens the Start menu.
- **Tray indicator** — Shows the active workspace number using assets from `assets/tray/ref/`.
- **Tray menu** — Right-click to jump to any workspace.
- **Settings: hotkeys** — Detects how many desktops exist and lets you assign switch/move hotkeys per workspace.
- **Settings: app rules** — Map executables to workspaces (e.g. `chrome.exe` → Workspace 1). When the app’s main window opens, it is moved there and that desktop is activated. A rule can also make the windows of a program float in tiled workspaces.
- **Move window hotkeys** — Send the focused window to a workspace and switch to it (default: `Win+Shift+1..9`).
- **Move windows from anywhere** — Hold `Win` and drag a window by any part of it. With the right button it is resized (**Settings > General**, off by default).
- **Tiled workspaces** — Windows share the screen automatically in a Fibonacci layout. Choose per workspace whether they float instead (**Settings > Tiling**). For programs you choose, only the first window of each process is tiled. The space around and between windows is configurable.
- **Active window** — Optional border with your color and width, and optional activation of the window that the mouse enters (**Settings > General**).
- **No workspace pop-up** (optional) — Hides the Windows 11 pop-up with the workspace name on each switch.
- **Automatic updates** — On launch BGWM checks GitHub releases; if a newer version exists it offers to download and run the installer. Declining a version stops prompts until the next release, and prompts are throttled to at most once every two days.

## Requirements

- **Windows 10 or 11**
- [Rust](https://rustup.rs/) stable (1.75+)
- **Visual Studio Build Tools** with *Desktop development with C++* (MSVC linker)
- [WebView2](https://developer.microsoft.com/en-us/microsoft-edge/webview2/) runtime (used by the settings UI)

Virtual desktop switching uses the `[winvd](https://crates.io/crates/winvd)` crate (undocumented Windows COM APIs). Some Windows builds may require recent updates for full compatibility.

## Build & run

```powershell
rustup default stable
rustup target add x86_64-pc-windows-msvc

git clone https://github.com/belizariogr/bgwm.git
cd bgwm
cargo build --release
cargo run --release
```

Development checks:

```powershell
cargo test
cargo clippy -- -D warnings
cargo fmt --check
```

Release binary:

```text
target\release\bgwm.exe
```

## Configuration

Settings are stored at:

```text
%USERPROFILE%\.config\bgwm\config.json
```

Workspace indices in the UI are **1-based** (Workspace 1 = first virtual desktop).

Default bindings:


| Action                             | Default hotkey     |
| ---------------------------------- | ------------------ |
| Switch to workspace N              | `Win+N` (N = 1..9) |
| Move focused window to workspace N | `Win+Shift+N`      |
| Switch window between floating and tiled (tiled workspaces) | `Win+Shift+F` |
| Select the tile to the left, right, above or below | `Win+arrow` |
| Move tile to the left, right, up or down | `Win+Shift+arrow` |
| Close the focused window | `Win+W` |
| Flip the split of a tile between side by side and stacked | `Win+Shift+O` |
| Grow or shrink a tile | `Win+Shift++` / `Win+Shift+-` |


Under **Settings > Key remaps** you can move what a key or combo does to another one. `Win` to `Win+Space`: only `Win+Space` opens the Start menu, and `Win` alone does nothing. Leave the new key empty to disable the original, such as `Win+H`. To swap two keys, add both directions. A held key is typed repeatedly, not held down, which some games notice. While a window running as administrator is focused, remaps work only if BGWM runs as administrator too.

Example config fragment:

```json
{
  "version": 1,
  "switch_hotkeys": { "1": "Win+1", "2": "Win+2" },
  "move_hotkeys": { "1": "Win+Shift+1" },
  "app_rules": [
    { "executable": "chrome.exe", "workspace": 1 }
  ]
}
```

Open **Settings** from the tray menu to edit bindings and app rules.

### Hotkeys already used by Windows or other programs

Your BGWM hotkeys always win, even if Windows, a game or a virtual machine registered them first or asks for them later. BGWM never closes or restarts another program (Explorer included) to get a hotkey. Removing the hotkey in BGWM gives it back at once.

Exception: while a window running **as administrator** is focused (some games do), Windows hides the keyboard from normal programs, so Windows may act on your hotkey instead.

**To have the hotkeys work every time, turn on Settings > General > Start BGWM when Windows starts.** BGWM then opens as administrator at sign-in, through a scheduled task. Windows asks for permission once. While it runs, BGWM has administrator rights, and any program that can replace `bgwm.exe` could gain them too. Programs opened by a launch hotkey do not get them.

Without that option, a hotkey in those windows works only if BGWM could also register it. For that, BGWM lists its keys in Explorer's `DisabledHotkeys` setting (for your user only), which Explorer reads when you sign in:

- Digits and most letters, such as `Win+1`, work in administrator windows after you sign out and in once.
- Some never do, such as `Win+A`, `Win+B` and `Win+N`.
- The setting works per key. Using `Win+1` also turns off the Windows shortcuts `Win+Ctrl+1`, `Win+Alt+1`, etc. from the next sign-in.

`Win+L` and `Ctrl+Alt+Del` are reserved by Windows and cannot be replaced.

### Programs that block synthetic keys

BGWM hands other Win combos, such as `Win+E`, back to Windows with synthetic keys. Some programs (e.g. game anti-cheat) block those for the whole computer. BGWM notices it and does the most common ones directly: `Win` alone, `Win+E`, `R`, `D`, `I`, `S`, `Q`, `A`, `N`, `K`, `L`, `Tab`, `Up`, `Down`, `Win+Shift+S` and `Win+Ctrl+Left/Right`. Others, such as `Win+V`, do not work until that program is closed.

### Hiding the pop-up with the workspace name

On every switch Windows 11 shows "Desktop 2" at the bottom of the screen and has no setting to turn it off. **Settings > General > Hide the Windows pop-up with the workspace name** stops it, also for switches not made by BGWM. Volume, brightness and the names in Task View stay as they are. Narrator also no longer reads the new workspace name.

The option is off by default because it loads a small library, `bgwm_explorer_hook.dll`, into Explorer. Explorer lets go of it when you turn the option off or close BGWM. If a Windows update makes it incompatible, the pop-up comes back; if Explorer ever crashes with it, BGWM turns the option off. Keep the file next to `bgwm.exe` if you copy the program by hand.

### Log

BGWM writes what each hotkey did and which program had the focus to `%USERPROFILE%\.config\bgwm\bgwm.log` (at most two files of 5 MB). Keys typed without the Win key and window titles are not logged.

## Architecture

BGWM runs as a single background process with a system-tray icon. It uses:

- A low-level keyboard hook for global hotkeys, so they win over any other owner. BGWM keeps the Win key from Windows and hands back what is not a BGWM hotkey, as one complete combo, so Win cannot get stuck. `RegisterHotKey` covers administrator windows, which hooks cannot see
- `[winvd](https://github.com/ciantic/VirtualDesktopAccessor/tree/rust/)` for desktop switch/move and change notifications
- WinEvent hooks for new application windows (app-to-workspace rules)
- `winit` event loop + `tray-icon` for the tray; `eframe`/`egui` for settings

See [AGENTS.md](./AGENTS.md) for module layout and agent guidelines.

## Contributing

If you wan to contribue, just create a PR.

## License

MIT — see [LICENSE](./LICENSE).