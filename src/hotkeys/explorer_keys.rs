//! Keeps Explorer from claiming the keys that BGWM uses.
//!
//! Explorer registers `Win+1`, `Win+E`, ... when it starts, except for the keys listed in
//! its `DisabledHotkeys` registry value. BGWM adds its own keys there and never touches the
//! Explorer process, so a new key becomes free the next time Explorer starts (sign-in).
//!
//! The value works per key, not per combo: listing `1` also frees `Win+Ctrl+1`.

use std::collections::BTreeSet;

use thiserror::Error;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ,
};

use super::registry::KeyCombo;

const EXPLORER_KEY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
const EXPLORER_VALUE: PCWSTR = w!("DisabledHotkeys");
/// Remembers which keys BGWM added, so entries made by the user are never removed.
const BGWM_KEY: PCWSTR = w!(r"Software\BGWM");
const BGWM_VALUE: PCWSTR = w!("DisabledExplorerHotkeys");

type Keys = BTreeSet<char>;

#[derive(Debug, Error)]
#[error("failed to {action} Explorer hotkey settings: {code:?}")]
pub struct ExplorerKeysError {
    action: &'static str,
    code: WIN32_ERROR,
}

/// Updates the list for the current bindings. `wanted` are all configured combos and
/// `refused` those that could not be registered.
pub(super) fn sync(wanted: &[KeyCombo], refused: &[KeyCombo]) -> Result<(), ExplorerKeysError> {
    let disabled = read(EXPLORER_KEY, EXPLORER_VALUE)?;
    let ours = read(BGWM_KEY, BGWM_VALUE)?;
    let (new_disabled, new_ours) = plan(&disabled, &ours, wanted, refused);

    // Ownership first when adding: if the second write fails, nothing is orphaned.
    if new_ours != ours {
        write(BGWM_KEY, BGWM_VALUE, &new_ours)?;
    }
    if new_disabled != disabled {
        write(EXPLORER_KEY, EXPLORER_VALUE, &new_disabled)?;
    }
    Ok(())
}

/// Gives every key back to Explorer. Used by the uninstaller.
pub fn release_explorer_keys() -> Result<(), ExplorerKeysError> {
    sync(&[], &[])
}

fn plan(disabled: &Keys, ours: &Keys, wanted: &[KeyCombo], refused: &[KeyCombo]) -> (Keys, Keys) {
    let in_use: Keys = wanted.iter().filter_map(explorer_char).collect();
    let mut new_ours: Keys = ours.intersection(&in_use).copied().collect();
    new_ours.extend(
        refused
            .iter()
            .filter_map(explorer_char)
            .filter(|key| !disabled.contains(key)),
    );

    let mut new_disabled: Keys = disabled.difference(ours).copied().collect();
    new_disabled.extend(&new_ours);
    (new_disabled, new_ours)
}

/// Explorer only supports letters and digits here.
fn explorer_char((modifiers, key): &KeyCombo) -> Option<char> {
    let key = char::from(u8::try_from(*key).ok()?);
    (modifiers.win && (key.is_ascii_uppercase() || key.is_ascii_digit())).then_some(key)
}

fn read(key: PCWSTR, value: PCWSTR) -> Result<Keys, ExplorerKeysError> {
    let mut buffer = [0u16; 128];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    // SAFETY: `size` is the size of `buffer` in bytes, and both outlive the call.
    let code = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    match code {
        ERROR_SUCCESS => Ok(String::from_utf16_lossy(&buffer[..size as usize / 2])
            .trim_end_matches('\0')
            .to_uppercase()
            .chars()
            .collect()),
        ERROR_FILE_NOT_FOUND => Ok(Keys::new()),
        code => Err(ExplorerKeysError {
            action: "read",
            code,
        }),
    }
}

fn write(key: PCWSTR, value: PCWSTR, keys: &Keys) -> Result<(), ExplorerKeysError> {
    let text: String = keys.iter().collect();
    let data: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `data` is null-terminated, its size is passed in bytes, and it outlives the call.
    let code = unsafe {
        if keys.is_empty() {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key, value)
        } else {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key,
                value,
                REG_SZ.0,
                Some(data.as_ptr().cast()),
                std::mem::size_of_val(data.as_slice()) as u32,
            )
        }
    };
    match code {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        code => Err(ExplorerKeysError {
            action: "write",
            code,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::Hotkey;

    fn combos(list: &[&str]) -> Vec<KeyCombo> {
        list.iter()
            .map(|s| Hotkey::parse(s).unwrap())
            .map(|hotkey| (hotkey.modifiers, hotkey.key.0))
            .collect()
    }

    fn keys(s: &str) -> Keys {
        s.chars().collect()
    }

    #[test]
    fn adds_only_refused_keys() {
        let wanted = combos(&["Win+1", "Win+2", "Win+Shift+N"]);
        let (disabled, ours) = plan(&keys(""), &keys(""), &wanted, &combos(&["Win+1", "Win+2"]));
        assert_eq!((disabled, ours), (keys("12"), keys("12")));
    }

    #[test]
    fn keeps_keys_that_are_registered_now() {
        let wanted = combos(&["Win+1", "Win+2"]);
        let (disabled, ours) = plan(&keys("12"), &keys("12"), &wanted, &[]);
        assert_eq!((disabled, ours), (keys("12"), keys("12")));
    }

    #[test]
    fn removes_its_unused_keys_but_not_those_of_the_user() {
        let (disabled, ours) = plan(&keys("12E"), &keys("12"), &combos(&["Win+1"]), &[]);
        assert_eq!((disabled, ours), (keys("1E"), keys("1")));
        let (disabled, ours) = plan(&keys("12E"), &keys("12"), &[], &[]);
        assert_eq!((disabled, ours), (keys("E"), keys("")));
    }

    #[test]
    fn does_not_adopt_a_key_the_user_already_disabled() {
        let wanted = combos(&["Win+E"]);
        let (disabled, ours) = plan(&keys("E"), &keys(""), &wanted, &wanted);
        assert_eq!((disabled, ours), (keys("E"), keys("")));
    }

    #[test]
    fn ignores_combos_explorer_cannot_disable() {
        let refused = combos(&["Win+Tab", "Win+F1", "Ctrl+1"]);
        let (disabled, _) = plan(&keys(""), &keys(""), &refused, &refused);
        assert!(disabled.is_empty());
    }
}
