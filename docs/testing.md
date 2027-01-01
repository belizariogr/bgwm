# Manual testing checklist

Run on **Windows 10 or 11** after building with `cargo run --release`.

## Tray

- [ ] Tray icon appears and shows the current workspace number (1-based).
- [ ] Icon updates immediately when switching desktops (Win+Tab, Ctrl+Win+Left/Right, or configured hotkeys).
- [ ] Right-click menu lists all workspaces; current workspace shows a checkmark.
- [ ] After Windows starts and signs in, the menu lists all workspaces within a few seconds, without switching.
- [ ] Selecting a workspace from the menu switches desktops.
- [ ] **Settings** opens the configuration window.
- [ ] **Exit** closes the app.

## Hotkeys (defaults: `Win+1..9` switch, `Win+Shift+1..9` move window)

- [ ] `Win+2` switches to workspace 2 without opening the Start menu.
- [ ] Pressing **Win alone** still opens the Start menu.
- [ ] In **Settings > Key remaps** map `Win` to `Win+Space`: `Win+Space` opens and closes the Start menu, Win alone does nothing, and `Win+E` still works. Remove it: Win alone opens the menu again.
- [ ] Map `Win+H` and `Ctrl+P` to nothing: they do nothing anywhere. `A` to nothing is refused.
- [ ] Map `Backspace` to `F8` and `F8` to `Backspace`: held, `F8` erases repeatedly. Swap two letters, also with Shift held. `CapsLock` to `Escape` alone is refused, as no key would be Escape.
- [ ] Map `Ctrl+C` to `Alt+Q` and `Alt+F4` to `Ctrl+Q`, and press the new ones: no menu opens, and no modifier stays pressed afterwards.
- [ ] `Win+W` in a dialog (e.g. Save as) closes only the dialog.
- [ ] `Win+W` closes a borderless window, and does nothing on the desktop, both taskbars, the Start menu and Task View.
- [ ] Turn on **Settings > General > Moving windows**: hold Win and drag a window by its content. It moves, the program gets no click, and the Start menu stays closed. Tiles swap and divide as with the title bar, Esc undoes it, and a maximized window is restored under the mouse. Without Win, and with it off, clicks are normal. Nothing happens in full screen.
- [ ] Same with the **right button**: the right and bottom edges follow the mouse, the others stay, and no context menu opens. Neighbors of a tile follow. In the last tile at the right the left edge follows instead, in the last one below the top edge, also when it reaches its smallest size. A tile with the whole width or height of the screen keeps it. Esc undoes it, and a maximized window is no longer maximized. Without Win the right button is normal.
- [ ] Unregistered combos (e.g. `Win+E` if not configured) keep default OS behavior.
- [ ] `Win+Shift+N` moves the focused window to workspace N and activates it.
- [ ] Two windows on workspace 1, both open before BGWM: focus the older one, switch to 4 and back; the older one is active. Same with one opened after BGWM.
- [ ] Release Win **before** the number: Start menu stays closed and no digit is typed.
- [ ] `Win+E`, then `Win+2` without releasing Win: both work.
- [ ] `Win+L`, unlock, then type normally: Win is not stuck and `Win+2` still works.
- [ ] Under full CPU load, `Win+N` never activates taskbar items.
- [ ] After signing out and in once: with an elevated window focused (e.g. Task Manager), switching and moving work.
- [ ] Repeat the `Win+N` checks with a program that drops injected keys (`LLKHF_INJECTED`): the Start menu stays closed.
- [ ] Start a program that registers `Win+2` or installs its own keyboard hook (e.g. a virtual machine): `Win+2` still switches, and the program keeps running.
- [ ] Hold Win, press `1`, `2`, `3`, release: all switch and the Start menu stays closed.
- [ ] Remove a hotkey in Settings: the Windows shortcut works again at once.
- [ ] Bind `Win+A`: it works; Settings asks to open BGWM as administrator only when it is not. With only the default hotkeys it does not ask.
- [ ] BGWM run as administrator, elevated window focused: hold Win and press `1`, `4`, `2`; all switch, without signing out first.
- [ ] Turn on **Start BGWM when Windows starts**: one UAC prompt, BGWM reopens elevated, also after sign-in; after declining it starts without administrator rights; turning it off deletes the task.
- [ ] Changing hotkeys never restarts Explorer.
- [ ] Sign out and in: hotkeys and a single tray icon are present.

## Settings

- [ ] Every tab, in a wide window and in the narrowest one: all blocks have the same width and margins, rows reach both sides, and no button is cut off.
- [ ] Desktop count matches Windows virtual desktop count after **Refresh desktop count**.
- [ ] Editing hotkeys and clicking **Save & Apply** persists to `%USERPROFILE%\.config\bgwm\config.json`.
- [ ] New hotkeys work without restarting the app.
- [ ] The Settings window shows the BGWM icon in the taskbar, also after an update.

## Workspace pop-up (Windows 11, **Hide the Windows pop-up with the workspace name**)

- [ ] On: switching with BGWM, Ctrl+Win+Left/Right and Task View never shows the workspace name; volume and brightness pop-ups still appear.
- [ ] Off, or BGWM closed: the pop-up is back and `bgwm_explorer_hook.dll` can be deleted.
- [ ] Many quick switches, and closing BGWM while switching: Explorer keeps the same process id and Event Viewer has no Explorer crash.
- [ ] Still works after signing in again and after Explorer restarts.
- [ ] Explorer ended with exit code `0xC0000005`: the option turns itself off.

## Active window (Settings > General)

- [ ] Turn on the border and choose color and width: it follows the focus, movements and resizes, and the corners are smooth. With 1 pixel it touches the window, also a floating one, and more grow outwards. Changes apply after saving.
- [ ] Maximized: the border is inside the screen and does not cover the taskbar. Full screen, minimized, Start menu open: no border.
- [ ] A floating window in front of the active tile also covers the border of the tile. An active floating window has the border too, also when activated with the mouse.
- [ ] Turn on activation by mouse: entering a window activates it, passing over it quickly does not. After `Win+arrow` the focus stays until the mouse enters another window.
- [ ] Nothing is activated while dragging, with a context menu or the Start menu open, or from a game in full screen.

## Tiling (Settings > Tiling)

- [ ] Without `config.json`, and in a new workspace: windows are tiled.
- [ ] Set a workspace from **Floating** to **Tiled** and save: its windows are arranged at once; other workspaces do not change.
- [ ] Open windows one by one: the 1st takes the screen, the 2nd the right half, the 3rd the lower half of that column, the 4th the right half of that.
- [ ] Open Explorer and other programs there: the window appears already in its place, without jumping.
- [ ] No gaps or overlaps between windows, nor with the taskbar, also with the display scaled (e.g. 150%).
- [ ] Close or minimize a window: the others take its space. Restore it: it returns to the same place.
- [ ] Open a program that starts maximized: it is tiled.
- [ ] Maximize a tile, open another window, restore the first: it returns to its place. Same with full screen (F11).
- [ ] Two tiles side by side: drag the edge between them, from either one. The other follows during the drag, and the sizes stay after switching workspaces or minimizing and restoring.
- [ ] Three tiles: same with the edge between the two stacked ones, and with a corner. Esc during the drag undoes it.
- [ ] Resize two tiles, close one and open it again: the split is back in the middle. Same with a program that closes to the tray.
- [ ] Drag an edge next to the border of the screen: it returns to its place when released.
- [ ] Two tiles side by side: drag one straight over the other. They swap. With the mouse in the lower corner of the other that is away from the dragged one, they become stacked, with the dragged one below, and the border shows it. Same from either window.
- [ ] Two tiles side by side, one narrower: swap them by dragging either one. Each keeps its width. Same with the heights of stacked ones.
- [ ] Two stacked tiles: drag the lower one over the middle of the upper one. They swap. In the upper left or upper right corner they become side by side, with the dragged one on that side. Dragging the upper one, the same with the lower corners.
- [ ] Three tiles: drag the last over the lower left corner of the first. Only the first block is divided.
- [ ] With two stacked tiles, close one and open it again: they are side by side.
- [ ] Drag a tile by its title straight over another one: that one moves at once to the free place, and a border in the accent color shows where the dragged one will go. Going on to a third tile, the second goes back. On release the window goes to the border and the border disappears.
- [ ] Drag the only tile of a workspace: no border appears, and it goes back on release.
- [ ] Drag a tile over another and back to its own place, or press Esc: everything goes back.
- [ ] With spacing 0, pull the top edge of a tile in the middle of a column to the top of the screen: it is resized and no windows are swapped.
- [ ] With two monitors, pull an outer edge far into the other monitor: the tile goes back. Drop a tile on a monitor with only minimized windows: it stays there.
- [ ] With two monitors, drop a tile on one of the other monitor: they swap. On an empty monitor, it stays there.
- [ ] Change both values of **Spacing** and save: the open windows move at once, with the same space on every side and between windows. With 0 they touch each other and the edges.
- [ ] With spacing, open a new window: it appears in its place without a jump.
- [ ] Dialogs (e.g. Save as, file properties) and the BGWM settings window are not tiled.
- [ ] `Win+Shift+F` on a tile: it floats in the middle of the screen and the others take its space. Again: it is tiled, in the last place. Move and resize it while floating, tile it and float it again: it returns to where it floated.
- [ ] Same hotkey on a window that floats because of **Tile only the first window**: it is tiled.
- [ ] Float a window over tiles and click a tile: the floating one stays in front, without flicker. Same after switching workspaces and back, and the focus returns to the last used window.
- [ ] Float two windows and put one of them in full screen (F11) and back, then tile both: clicking a tile does not cover other floating windows.
- [ ] With it floating, put a tile in full screen (F11, a video): nothing covers it. Leave full screen: the floating one is in front again. Maximize the floating one and go to a tile with Alt+Tab: the tile is visible.
- [ ] Float two windows that overlap, put a tile in full screen and leave it: the same one of the two is still in front. Same after setting the workspace to **Floating**.
- [ ] On a monitor without a taskbar (or with it hidden automatically), focus a maximized tile: floating windows stay in front of it.
- [ ] Tile it again, set the workspace to **Floating**, or exit BGWM: the window no longer stays in front.
- [ ] `Win+arrow`: the nearest tile on that side gets the focus, also on another monitor and from a floating window. Without one nothing happens.
- [ ] `Win+Shift+arrow` on a tile: it swaps with the nearest tile on that side, keeps its size in that direction and the focus. Without one there nothing happens. With two monitors, from the edge it swaps with a tile of the other one.
- [ ] `Win+Shift+O` on a tile: it and its neighbor change between side by side and stacked. Alone it does nothing.
- [ ] `Win+Shift++` and `Win+Shift+-` on a tile, with the keys of the main keyboard and of the number pad: it grows and shrinks a bit at each press, and its neighbor follows. Side by side only the width changes, stacked only the height.
- [ ] In a floating workspace Windows gets those combos: `Win+arrow` snaps the window and `Win+Shift+Left/Right` moves it to the other monitor. Same with a combo that has no Win key, e.g. `Alt+Left` in a browser. Back in a tiled one they act on tiles again.
- [ ] `Win+W`, in tiled and floating workspaces: the focused window closes, and one with unsaved work asks first. Held down it closes only one. On the desktop nothing happens, and the widgets do not open.
- [ ] Change it in **Settings > Hotkeys > Application hotkeys**, or leave it empty: works after saving. With a hotkey already used, saving shows an error.
- [ ] Add a program to **Tile only the first window**, e.g. WhatsApp: its main window is tiled and a call window floats with its own size. Same with the main window minimized or on another workspace.
- [ ] List Notepad and open two windows (one process): the second floats. List `explorer.exe` and run `explorer.exe C:\Windows` twice (a process for each window): both are tiled.
- [ ] Programs not in that list: all their windows are tiled.
- [ ] Move a window there with `Win+Shift+N`: it goes last, and the workspace it left is arranged on return.
- [ ] An app rule to a tiled workspace: the window is tiled there and never in the workspace it opened in.
- [ ] Two monitors: each has its own layout; a window dragged to the other one joins that layout.
- [ ] Change the resolution or move the taskbar: the windows are arranged again.
- [ ] Set it back to **Floating**: windows stay where they are and can be moved freely.

## App rules

- [ ] Add a rule (e.g. `notepad.exe` → workspace 2).
- [ ] Launch the app; its main window moves to workspace 2 and that desktop is activated.
- [ ] Same with a program that creates helper windows while starting (e.g. BGMail), opened from the Start menu or taskbar.
- [ ] Close it and open it again: it is routed again.
- [ ] Rule with a launch hotkey and no workspace (e.g. Alacritty): the hotkey opens the app focused, ready to type.
- [ ] With that app open on another workspace, or minimized: the hotkey goes to its workspace and focuses it, also when another window was used last there.
- [ ] Rule with **Windows** set to **Floating** and nothing else: new windows of the program open where it puts them, without jumping to a tile first, and stay in front of the tiles. `Win+Shift+F` tiles one.
- [ ] Change that rule with a tiled window of the program open, and save: it goes to the middle and the others take its space. Back to **Tiled**: it gets a tile again. Same when it was minimized meanwhile, once restored.

## Edge cases

Found with live tests on Windows 11, one monitor. Repeat them after changes to hooks, focus or drags.

Must keep working:

- [ ] A program that does not respond: `Win+drag` on it does nothing, `Win+arrow` leaves it at once, and Esc, hotkeys and other drags still work. Windows skips our hooks while BGWM waits for a busy window, so a missed release once left a drag going.
- [ ] A program that stops responding in the middle of a resize: one second after the release, Esc and other drags work again.
- [ ] The other mouse button during a drag with Win ends it, and no context menu opens.
- [ ] Win released before the mouse button: the drag goes on until the button is released.
- [ ] `Win+W` held down, in a window that refuses to close: it is asked only once.
- [ ] A remap that leads to a BGWM hotkey runs it: with `A` and `B` swapped and `Win+B` opening a program, `Win+A` opens it too.
- [ ] Two swapped keys typed quickly keep their order. A hotkey whose key is also remapped types nothing if Win is released first.
- [ ] An invalid `config.json` is refused as a whole, and the bindings in use stay.
- [ ] 50 quick workspace switches: same number of handles, and Explorer does not restart.

Known limits, not bugs:

- A window that does not respond cannot be selected with `Win+arrow`.
- A window with a title bar that covers the whole monitor without being maximized counts as full screen and is not tiled.
- Windows of a fixed size are not tiled.
- A remapped key that is held sends repeated presses, so games do not see it as held.
- In floating workspaces `Win+arrow` goes to Windows, which does nothing if **Snap windows** is off in its settings.
- Input simulated by a normal program does not reach elevated windows, so these must be tested by hand.
- An error in Settings moves the content down, so a second quick click may hit another row.

## Logging

Set `RUST_LOG=bgwm=debug` to see routing and desktop API activity in the console when running from a terminal.
