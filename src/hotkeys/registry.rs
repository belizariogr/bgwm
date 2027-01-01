//! Decides which hotkeys to register and unregister.
//!
//! Pure logic: Windows is reached only through [`HotkeyApi`], so every rule is testable.

use std::collections::{HashMap, HashSet};

use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

use super::parser::number_pad_key;
use super::{Hotkey, Modifiers, WindowCommand};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyAction {
    SwitchWorkspace(u32),
    MoveWindowToWorkspace(u32),
    LaunchExecutable(String),
    Window(WindowCommand),
    /// Types the other combo instead, or nothing. Only the hook does this.
    Remap(Option<KeyCombo>),
}

impl HotkeyAction {
    /// For the `+` or `-` of the number pad, which also type those of the number pad.
    pub fn on_number_pad(&self) -> Self {
        match self {
            Self::Remap(Some((modifiers, key))) => {
                let key = number_pad_key(VIRTUAL_KEY(*key)).map_or(*key, |key| key.0);
                Self::Remap(Some((*modifiers, key)))
            }
            other => other.clone(),
        }
    }

    /// Turned off in floating workspaces.
    pub(super) fn needs_tiles(&self) -> bool {
        matches!(self, Self::Window(command) if !command.works_without_tiles())
    }
}

pub type KeyCombo = (Modifiers, u16);

pub(super) trait HotkeyApi {
    /// Returns false when the combo is owned by someone else.
    fn register(&mut self, id: i32, combo: KeyCombo) -> bool;
    fn unregister(&mut self, id: i32);
}

#[derive(Debug)]
struct Binding {
    name: String,
    action: HotkeyAction,
    /// Set while the hotkey is registered.
    id: Option<i32>,
    /// Someone else owned the combo at the last attempt.
    refused: bool,
}

impl Binding {
    fn is_window_hotkey(&self) -> bool {
        matches!(self.action, HotkeyAction::Window(_))
    }
}

#[derive(Debug, Default)]
pub(super) struct Registry {
    bindings: HashMap<KeyCombo, Binding>,
    last_id: i32,
    window_hotkeys_off: bool,
}

impl Registry {
    /// Makes the registered set match `bindings`. Combos that stay are not touched.
    pub fn apply(&mut self, api: &mut impl HotkeyApi, bindings: Vec<(Hotkey, HotkeyAction)>) {
        let mut old = std::mem::take(&mut self.bindings);
        for (hotkey, action) in bindings {
            let combo = (hotkey.modifiers, hotkey.key.0);
            self.bindings.entry(combo).or_insert_with(|| Binding {
                name: hotkey.display,
                action,
                id: old.remove(&combo).and_then(|binding| binding.id),
                refused: false,
            });
        }
        for id in old.into_values().filter_map(|binding| binding.id) {
            api.unregister(id);
        }
        // Also tried while they are off, as only that tells which ones are refused.
        let window_hotkeys_off = std::mem::take(&mut self.window_hotkeys_off);
        self.claim(api);
        if window_hotkeys_off {
            self.set_window_hotkeys(api, false);
        }
    }

    /// While off, window hotkeys keep their bindings but are not registered, so that Windows and
    /// other programs get the combos. Returns true if anything was registered.
    pub fn set_window_hotkeys(&mut self, api: &mut impl HotkeyApi, on: bool) -> bool {
        self.window_hotkeys_off = !on;
        if on {
            return self.claim(api);
        }
        for binding in self.bindings.values_mut() {
            if binding.action.needs_tiles() {
                if let Some(id) = binding.id.take() {
                    api.unregister(id);
                }
            }
        }
        false
    }

    /// Tries to register what is still missing. Returns true if anything was registered.
    pub fn claim(&mut self, api: &mut impl HotkeyApi) -> bool {
        let mut claimed = false;
        for (combo, binding) in &mut self.bindings {
            if binding.id.is_some() || (self.window_hotkeys_off && binding.action.needs_tiles()) {
                continue;
            }
            let id = self.last_id + 1;
            binding.refused = !api.register(id, *combo);
            if !binding.refused {
                self.last_id = id;
                binding.id = Some(id);
                claimed = true;
            }
        }
        claimed
    }

    pub fn clear(&mut self, api: &mut impl HotkeyApi) {
        self.apply(api, Vec::new());
    }

    pub fn action(&self, id: i32) -> Option<&HotkeyAction> {
        self.bindings
            .values()
            .find(|binding| binding.id == Some(id))
            .map(|binding| &binding.action)
    }

    pub fn combos(&self) -> Vec<KeyCombo> {
        self.bindings.keys().copied().collect()
    }

    pub fn registered_combos(&self) -> HashSet<KeyCombo> {
        self.bindings
            .iter()
            .filter(|(_, binding)| binding.id.is_some())
            .map(|(combo, _)| *combo)
            .collect()
    }

    pub fn missing_combos(&self) -> Vec<KeyCombo> {
        self.bindings
            .iter()
            .filter(|(_, binding)| binding.refused)
            .map(|(combo, _)| *combo)
            .collect()
    }

    /// Display names of the refused combos that the user should know about. Window hotkeys are only
    /// lost while an elevated window is focused, and BGWM could not move that one anyway.
    pub fn missing_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .bindings
            .values()
            .filter(|binding| binding.refused && !binding.is_window_hotkey())
            .map(|binding| binding.name.clone())
            .collect();
        names.sort();
        // `+` and `-` have a second combo with the same name, in the number pad.
        names.dedup();
        names
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeWindows {
        foreign: HashSet<KeyCombo>,
        ours: HashMap<i32, KeyCombo>,
    }

    impl FakeWindows {
        fn owned_by_others(list: &[&str]) -> Self {
            Self {
                foreign: list.iter().map(|s| combo(s)).collect(),
                ..Default::default()
            }
        }

        fn id(&self, hotkey: &str) -> Option<i32> {
            self.ours
                .iter()
                .find(|(_, c)| **c == combo(hotkey))
                .map(|(id, _)| *id)
        }
    }

    impl HotkeyApi for FakeWindows {
        fn register(&mut self, id: i32, combo: KeyCombo) -> bool {
            assert!(!self.ours.contains_key(&id), "id reused");
            if self.foreign.contains(&combo) || self.ours.values().any(|c| *c == combo) {
                return false;
            }
            self.ours.insert(id, combo);
            true
        }

        fn unregister(&mut self, id: i32) {
            assert!(self.ours.remove(&id).is_some(), "unknown id");
        }
    }

    fn combo(s: &str) -> KeyCombo {
        let hotkey = Hotkey::parse(s).unwrap();
        (hotkey.modifiers, hotkey.key.0)
    }

    fn bind(list: &[(&str, u32)]) -> Vec<(Hotkey, HotkeyAction)> {
        list.iter()
            .map(|(s, ws)| {
                (
                    Hotkey::parse(s).unwrap(),
                    HotkeyAction::SwitchWorkspace(*ws),
                )
            })
            .collect()
    }

    #[test]
    fn registers_all_and_finds_the_action() {
        let (mut win, mut reg) = (FakeWindows::default(), Registry::default());
        reg.apply(&mut win, bind(&[("Win+1", 1), ("Win+2", 2)]));
        assert!(reg.missing_names().is_empty());
        let id = win.id("Win+2").unwrap();
        assert_eq!(reg.action(id), Some(&HotkeyAction::SwitchWorkspace(2)));
    }

    #[test]
    fn changing_only_the_action_keeps_the_registration() {
        let (mut win, mut reg) = (FakeWindows::default(), Registry::default());
        reg.apply(&mut win, bind(&[("Win+1", 1)]));
        let id = win.id("Win+1").unwrap();
        reg.apply(&mut win, bind(&[("Win+1", 7)]));
        assert_eq!(win.id("Win+1"), Some(id));
        assert_eq!(reg.action(id), Some(&HotkeyAction::SwitchWorkspace(7)));
    }

    #[test]
    fn removed_combo_is_released() {
        let (mut win, mut reg) = (FakeWindows::default(), Registry::default());
        reg.apply(&mut win, bind(&[("Win+1", 1), ("Win+2", 2)]));
        let id = win.id("Win+2").unwrap();
        reg.apply(&mut win, bind(&[("Win+1", 1)]));
        assert_eq!(win.id("Win+2"), None);
        assert_eq!(reg.action(id), None);
    }

    #[test]
    fn refused_combo_is_reported_and_claimed_once_it_is_free() {
        let mut win = FakeWindows::owned_by_others(&["Win+2"]);
        let mut reg = Registry::default();
        reg.apply(&mut win, bind(&[("Win+1", 1), ("Win+2", 2)]));
        assert_eq!(reg.missing_names(), ["Win+2"]);
        assert_eq!(reg.missing_combos(), [combo("Win+2")]);
        assert!(win.id("Win+1").is_some());
        assert!(!reg.claim(&mut win));

        win.foreign.clear();
        assert!(reg.claim(&mut win));
        assert!(reg.missing_names().is_empty());
    }

    #[test]
    fn duplicate_binding_keeps_the_first() {
        let (mut win, mut reg) = (FakeWindows::default(), Registry::default());
        reg.apply(&mut win, bind(&[("Win+1", 1), ("Win+1", 2)]));
        let id = win.id("Win+1").unwrap();
        assert_eq!(reg.action(id), Some(&HotkeyAction::SwitchWorkspace(1)));
    }

    #[test]
    fn window_hotkeys_are_released_while_off() {
        let mut win = FakeWindows::owned_by_others(&["Win+Left"]);
        let mut reg = Registry::default();
        let window = |s: &str| {
            let action = HotkeyAction::Window(WindowCommand::Grow);
            (Hotkey::parse(s).unwrap(), action)
        };
        let all = || {
            let mut all = bind(&[("Win+1", 1)]);
            all.extend([window("Win+Left"), window("Alt+Left")]);
            all
        };
        reg.apply(&mut win, all());
        assert!(win.id("Alt+Left").is_some());

        reg.set_window_hotkeys(&mut win, false);
        assert!(HotkeyAction::Window(WindowCommand::Grow).needs_tiles());
        assert!(!HotkeyAction::Window(WindowCommand::Close).needs_tiles());
        // Also after the timer and after saving the settings.
        for _ in 0..2 {
            assert!(!reg.claim(&mut win));
            assert_eq!(win.id("Alt+Left"), None);
            assert!(win.id("Win+1").is_some());
            assert_eq!(reg.missing_combos(), [combo("Win+Left")]);
            // Not worth a warning.
            assert!(reg.missing_names().is_empty());
            assert_eq!(reg.registered_combos(), HashSet::from([combo("Win+1")]));
            reg.apply(&mut win, all());
        }

        reg.set_window_hotkeys(&mut win, true);
        assert!(win.id("Alt+Left").is_some());
    }

    #[test]
    fn number_pad_twin_of_a_remap_types_its_number_pad_key() {
        let twin = HotkeyAction::Remap(Some(combo("Shift+-"))).on_number_pad();
        let minus = Hotkey::parse("Shift+-").unwrap().on_number_pad().unwrap();
        assert_eq!(
            twin,
            HotkeyAction::Remap(Some((minus.modifiers, minus.key.0)))
        );
        for other in [
            HotkeyAction::Remap(Some(combo("F5"))),
            HotkeyAction::Remap(None),
        ] {
            assert_eq!(other.on_number_pad(), other);
        }
    }

    #[test]
    fn refused_number_pad_twin_is_reported_once() {
        let plus = Hotkey::parse("Win++").unwrap();
        let twin = plus.on_number_pad().unwrap();
        let mut win = FakeWindows {
            foreign: [&plus, &twin].map(|h| (h.modifiers, h.key.0)).into(),
            ..Default::default()
        };
        let mut reg = Registry::default();
        let action = HotkeyAction::SwitchWorkspace(1);
        reg.apply(&mut win, vec![(plus, action.clone()), (twin, action)]);
        assert_eq!(reg.missing_names(), ["Win++"]);
    }

    #[test]
    fn clear_releases_everything() {
        let (mut win, mut reg) = (FakeWindows::default(), Registry::default());
        reg.apply(&mut win, bind(&[("Win+1", 1), ("Win+2", 2)]));
        reg.clear(&mut win);
        assert!(win.ours.is_empty());
    }
}
