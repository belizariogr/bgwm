//! Types the key that replaces another one.

use std::mem::size_of;

use tracing::warn;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_APPS, VK_DELETE,
    VK_DOWN, VK_END, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP, VK_NEXT,
    VK_NUMLOCK, VK_PRIOR, VK_RCONTROL, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SNAPSHOT, VK_UP,
    VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
};

use super::hook::MASK_KEY;
use super::registry::KeyCombo;
use super::win_key::OWN_INPUT;
use super::Modifiers;

/// The Win key pressed and released alone, which is a tap and not a modifier.
pub(super) const WIN_ALONE: KeyCombo = (Modifiers::NONE, VK_LWIN.0);

/// On the keyboard they have a twin in the number pad, or come with a prefix.
const EXTENDED_KEYS: [VIRTUAL_KEY; 24] = [
    VK_LEFT,
    VK_RIGHT,
    VK_UP,
    VK_DOWN,
    VK_INSERT,
    VK_DELETE,
    VK_HOME,
    VK_END,
    VK_PRIOR,
    VK_NEXT,
    VK_SNAPSHOT,
    VK_NUMLOCK,
    VK_APPS,
    VK_LWIN,
    VK_RWIN,
    VK_RCONTROL,
    VK_RMENU,
    VK_VOLUME_MUTE,
    VK_VOLUME_DOWN,
    VK_VOLUME_UP,
    VK_MEDIA_NEXT_TRACK,
    VK_MEDIA_PREV_TRACK,
    VK_MEDIA_STOP,
    VK_MEDIA_PLAY_PAUSE,
];

/// Key and whether it goes down.
type Event = (VIRTUAL_KEY, bool);

/// The whole press of `target`, so no key can stay pressed. Modifiers that are held but not part of
/// it are released meanwhile.
fn events(target: KeyCombo, is_down: impl Fn(VIRTUAL_KEY) -> bool) -> Vec<Event> {
    let (modifiers, vk) = target;
    let mut release = Vec::new();
    let mut press = Vec::new();
    for (wanted, keys) in [
        (modifiers.ctrl, [VK_LCONTROL, VK_RCONTROL]),
        (modifiers.alt, [VK_LMENU, VK_RMENU]),
        (modifiers.shift, [VK_LSHIFT, VK_RSHIFT]),
        (modifiers.win, [VK_LWIN, VK_RWIN]),
    ] {
        let held = keys.into_iter().filter(|key| is_down(*key));
        if !wanted {
            release.extend(held);
        } else if held.count() == 0 {
            press.push(keys[0]);
        }
    }

    // Alt and Win open a menu when released, unless another key was pressed meanwhile.
    let mask = |keys: &[VIRTUAL_KEY]| {
        let opens_menu = [VK_LMENU, VK_RMENU, VK_LWIN, VK_RWIN]
            .iter()
            .any(|key| keys.contains(key));
        let tap = opens_menu.then_some([(MASK_KEY, true), (MASK_KEY, false)]);
        tap.into_iter().flatten()
    };
    let mut events = Vec::new();
    events.extend(mask(&release));
    events.extend(release.iter().map(|key| (*key, false)));
    events.extend(press.iter().map(|key| (*key, true)));
    events.extend(mask(&press));
    events.extend([(VIRTUAL_KEY(vk), true), (VIRTUAL_KEY(vk), false)]);
    events.extend(press.iter().rev().map(|key| (*key, false)));
    events.extend(release.iter().map(|key| (*key, true)));
    events.extend(mask(&release));
    events
}

pub(super) fn send(target: KeyCombo, is_down: impl Fn(VIRTUAL_KEY) -> bool) {
    let inputs: Vec<INPUT> = events(target, is_down)
        .into_iter()
        .map(|(key, down)| {
            let mut flags = KEYBD_EVENT_FLAGS(0);
            if EXTENDED_KEYS.contains(&key) {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if !down {
                flags |= KEYEVENTF_KEYUP;
            }
            // Games read the scan code.
            // SAFETY: no preconditions.
            let scan_code = unsafe { MapVirtualKeyW(key.0.into(), MAPVK_VK_TO_VSC) };
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: key,
                        wScan: scan_code as u16,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: OWN_INPUT,
                    },
                },
            }
        })
        .collect();
    // SAFETY: `inputs` is a valid slice of initialized values.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        warn!("Windows accepted only {sent} keys of a remap");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::Hotkey;

    fn typed(target: &str, held: &[VIRTUAL_KEY]) -> Vec<Event> {
        let hotkey = Hotkey::parse(target).unwrap();
        events((hotkey.modifiers, hotkey.key.0), |key| held.contains(&key))
    }

    const C: VIRTUAL_KEY = VIRTUAL_KEY(b'C' as u16);
    const TAP_C: [Event; 2] = [(C, true), (C, false)];
    const MASK: [Event; 2] = [(MASK_KEY, true), (MASK_KEY, false)];

    #[test]
    fn presses_and_releases_the_missing_modifiers() {
        assert_eq!(typed("C", &[]), TAP_C);
        let expected = [&[(VK_LCONTROL, true)][..], &TAP_C, &[(VK_LCONTROL, false)]].concat();
        assert_eq!(typed("Ctrl+C", &[]), expected);
        // Already held, also if it is the right one.
        assert_eq!(typed("Ctrl+C", &[VK_RCONTROL]), TAP_C);
    }

    #[test]
    fn releases_held_modifiers_meanwhile() {
        let expected = [&[(VK_LSHIFT, false)][..], &TAP_C, &[(VK_LSHIFT, true)]].concat();
        assert_eq!(typed("C", &[VK_LSHIFT]), expected);
    }

    #[test]
    fn alt_and_win_open_no_menu() {
        let expected = [
            &MASK[..],
            &[(VK_LMENU, false)],
            &TAP_C,
            &[(VK_LMENU, true)],
            &MASK,
        ]
        .concat();
        assert_eq!(typed("C", &[VK_LMENU]), expected);
        let expected = [&[(VK_LWIN, true)][..], &MASK, &TAP_C, &[(VK_LWIN, false)]].concat();
        assert_eq!(typed("Win+C", &[]), expected);
    }

    #[test]
    fn nothing_stays_changed() {
        let all = [VK_LCONTROL, VK_RMENU, VK_LSHIFT, VK_RWIN];
        for held in [&all[..], &all[..2], &[]] {
            for target in ["C", "Ctrl+Alt+C", "Win+Shift+C"] {
                let mut down = held.to_vec();
                for (key, goes_down) in typed(target, held) {
                    assert_eq!(down.contains(&key), !goes_down);
                    down.retain(|other| *other != key);
                    if goes_down {
                        down.push(key);
                    }
                }
                down.sort_by_key(|key| key.0);
                let mut held = held.to_vec();
                held.sort_by_key(|key| key.0);
                assert_eq!(down, held);
            }
        }
    }
}
