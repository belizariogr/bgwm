# src/hotkeys/ — Global hotkeys

## Purpose

BGWM hotkeys always win, without closing or restarting another program, and the Win key keeps
working for everything else.

## Ownership

- `hook.rs`: low-level keyboard hook; the pure logic is in `Keys`.
- `engine.rs`: the hotkey thread, which joins the hook and `RegisterHotKey`.
- `registry.rs`: which combos to register, and `HotkeyAction`. Pure, tested with a fake Windows.
- `commands.rs`: `WindowCommand`, the list of window hotkeys with name and default. A new one only needs
  an entry there and its action in `src/app.rs`.
- `window_drag.rs`: mouse hook that moves a window dragged with Win held.
- `win_key.rs`: gives Windows back what belongs to it.
- `remap.rs`: types the combo that replaces another one.
- `explorer_keys.rs`: Explorer's `DisabledHotkeys` setting.
- `foreground.rs`: focus changes, for the hook and the log.
- `parser.rs`: text to hotkey and back, and the help shown in Settings.
- Does not own: what an action does (`src/app.rs`), elevation (`src/startup/`).

## Local Contracts

- The behavior promised to the user is in the root `AGENTS.md`, section 1.
- The hook only decides and posts. Anything slow runs after it returned (`run_windows_actions`).
- An action runs once per press, although both mechanisms may see the same key.
- While a hotkey uses Win, Windows never sees the physical Win key.

## Decisions

- **Hook and `RegisterHotKey` together.** The hook runs before Windows looks up the owner of a
  combo, so it beats programs that registered first. It sees nothing while an elevated window is
  focused, which registration covers.
- **The hook is reinstalled every second.** Windows calls the newest hook first and silently drops
  one that answers late, and it notifies about neither.
- **The Win key is kept instead of letting it through and hiding the Start menu**, which flashed on
  screen and could leave Win stuck.
- **Combos that are not ours are sent complete, Win release included.** Win can never stay pressed.
- **The arrival of synthetic keys is checked**, with a private hotkey sent first. Anti-cheat
  software drops them silently. The common combos then have direct replacements.
- **Explorer's keys are freed through `DisabledHotkeys`**, effective at the next sign-in, because
  restarting Explorer is not acceptable. It works per key, not per combo. Keys added by BGWM are
  remembered in `HKCU\Software\BGWM`, so the user's own entries are never removed.
- **The hotkey thread has time-critical priority**: under load, a late hook lets Windows act.

- **A default must not be a letter combo that Windows already owns**, if the letter alone with Win
  matters: freeing `Win+Shift+R` would also take `Win+R` from Explorer. That is why flipping a split is
  `Win+Shift+O`. Arrows cannot be freed, so they have no such effect.

- **Closing the window is `Win+W`** (user), which takes the widgets key from Explorer, against the rule above.
  It works in floating workspaces too. It asks as the close button does, so unsaved work is not lost, and
  never reaches the desktop, where it would ask to shut down.

- **A remap moves what a key does to another key, or to none** (user). `Win` to `Win+Space`: only `Win+Space`
  opens the Start menu. This is the opposite of most remappers, where the first key types the second one,
  which the user found inverted. An empty new key disables the original, so no separate list is needed.
- **A key needed for typing must stay available somewhere**, or a typing error in the settings would take a
  letter from the keyboard. So taking `A` as a new key needs a remap of `A` as well.
- **`Win` alone is a key in remaps** (user), on both sides. That replaces the separate Start menu hotkey of
  1.1.0, whose setting is not converted (user). Other modifiers alone are refused: they always reach Windows.
- **Remaps are not registered with `RegisterHotKey`**, only hooked. Registration would also catch the keys that
  another remap types, and two swapped keys would never end. So in elevated windows they need an elevated BGWM.
- **A remapped key without modifiers is also remapped with them**, and they are kept: with A and B swapped,
  `Shift+A` is `Shift+B`. BGWM hotkeys with that key come first.
- **What a remap types is not remapped again**, so keys can be swapped.
- **Each press or auto-repeat types the whole target**, releases included, so nothing stays pressed if a
  key-up is missed. The price: a game sees taps, not a held key.

- **`+` is a separator and also a key**: the last one of `Win++` is the key. A hotkey with `+` or `-`
  also works in the number pad, where they are other keys for Windows.

- **In floating workspaces the combos of window hotkeys go to Windows, except closing**, as they would do nothing there
  and `Win+arrows` snap windows. The hook ignores them and their `RegisterHotKey` registration is released,
  or Windows would still send us the combo. The bindings stay: removing them would rewrite
  `DisabledHotkeys` at every switch.

- **Settings does not ask for administrator rights because of window hotkeys.** Those combos are only lost
  while an elevated window is focused, which BGWM cannot move without such rights, and `Win+arrows` cannot
  be freed, so the message would never go away.

- **Holding Win and dragging a window from anywhere moves it** (user). Off by default, and the mouse hook
  exists only while it is on, as it sees every mouse event. The program does not get the click. Windows
  in full screen are left alone, for games.
- **The right button resizes instead** (user): the right and the bottom edge, wherever the mouse is.
- **The last tile at the right or at the bottom is resized by its left or top edge** (user), as the other is
  the end of the screen. One that takes the whole width or height is not resized in that direction. The
  tiler tells the edges when the drag starts (`set_resized_edges`).
- **BGWM moves the window itself, on a thread of its own.** The move of Windows needs the click that the
  program must not get. It sends the same events as a normal drag, so tiles swap and divide as usual.
- **Never wait for a window that may be busy** (`is_responding`). While a BGWM thread shares its input with such
  a window, Windows skips the hooks, and releases are missed.
- **A drag whose program stopped responding is abandoned one second after the release.** Resizing waits for
  the program, and Esc and further drags must not wait with it.
- **A Win key that was silent for 10 seconds does not count as held** for the mouse, or a missed release
  would turn every click into a drag.

## Work Guidance

- Test Win alone and Win combos by hand after any change here (`docs/testing.md`, Hotkeys).

## Verification

- `cargo test hotkeys`

## Child DOX Index

_(none)_
