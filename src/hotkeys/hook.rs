//! Low-level keyboard hook: takes our combos before anyone else sees them.
//!
//! Windows gives a hotkey to the first program that registers it. The hook runs before that
//! lookup, so our combos win over Explorer, games and virtual machines without touching
//! those programs.
//!
//! While any hotkey uses Win, Windows never sees the physical Win key: we decide what each
//! press means and give the rest back (see [`super::win_key`]). So the Start menu cannot open
//! after a combo, and no other program can react to it.
//!
//! The other modifiers always reach Windows. Win combos started while the hook was blind are
//! also left to Windows, as it already knows that Win is down.
//!
//! Windows calls hooks from the newest to the oldest, and silently drops one that answers
//! too late. [`KeyboardHook::refresh`] solves both by installing the hook again.
//!
//! Limitation: Windows does not call the hook while an elevated window has focus, unless
//! BGWM is elevated too. `RegisterHotKey` covers that case (see [`super::engine`]).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::mem::size_of;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tracing::{debug, warn};
use windows::Win32::Foundation::{HINSTANCE, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL, VK_RMENU,
    VK_RSHIFT, VK_RWIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, HHOOK,
    KBDLLHOOKSTRUCT, LLKHF_EXTENDED, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
};

use super::registry::{HotkeyAction, KeyCombo};
use super::remap::{self, WIN_ALONE};
use super::win_key::{self, Combo, WindowsAction, OWN_INPUT};
use super::{window_drag, Modifiers};

/// Unassigned key. The engine registers it with every Win/Alt combination, so the tap is
/// consumed by us and never reaches an application.
pub(super) const MASK_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// Ids of the hotkeys for [`MASK_KEY`], above those used for the bindings.
pub(super) const MASK_ID: i32 = 0xBF00;

/// Posted to the hook's thread when [`KeyboardHook::run_windows_actions`] must be called.
pub(super) const WM_WINDOWS_ACTION: u32 = WM_APP + 2;

/// Longest gap between auto-repeats of a held key (the slowest Windows setting is ~1 s).
/// A later key-down is a new press, even if its key-up was missed.
const REPEAT_WINDOW_MS: u32 = 1_200;
/// Forgets a modifier only we have seen when the keyboard was idle for this long: its key-up
/// may have been missed. Held keys auto-repeat, so they do not look idle.
const UNSEEN_MODIFIER_MS: u32 = 10_000;
/// The hook is not reinstalled right after a key, as it is working and might be in use.
const BUSY: Duration = Duration::from_millis(300);

const MODIFIER_KEYS: [VIRTUAL_KEY; 8] = [
    VK_LCONTROL,
    VK_RCONTROL,
    VK_LMENU,
    VK_RMENU,
    VK_LSHIFT,
    VK_RSHIFT,
    VK_LWIN,
    VK_RWIN,
];

pub(super) type OnAction = Rc<dyn Fn(HotkeyAction)>;

#[derive(Debug, PartialEq, Eq)]
enum Decision {
    /// Not ours: other hooks and Windows handle it.
    Pass,
    /// Goes to Windows, hidden from other hooks.
    Deliver,
    Swallow,
    /// Runs the action, then swallows or delivers the key.
    Fire {
        action: HotkeyAction,
        deliver: bool,
    },
    /// Swallows the key and has Windows do something instead.
    Return(WindowsAction),
    /// Win or Alt was released while Windows knows nothing about the main key.
    PassAfterMask,
}

/// Decides what happens to each key. Pure logic.
#[derive(Default)]
struct Keys {
    bindings: HashMap<KeyCombo, HotkeyAction>,
    /// Window hotkeys count as not ours, so that Windows can use the same combos.
    window_hotkeys_off: bool,
    /// Win is also needed for dragging windows with the mouse.
    win_drags_windows: bool,
    /// Combos registered to us: Windows sends them only to our thread.
    registered: HashSet<KeyCombo>,
    /// Main keys of our combos that are down.
    fired: HashSet<u16>,
    /// Main keys that are down and hidden from Windows.
    hidden: HashSet<u16>,
    /// Fired by the hook and also delivered, so a `WM_HOTKEY` for the same press follows.
    delivered: Option<(u16, u32)>,
    /// The key that fired last, with the time of its last key-down. Cleared by any other
    /// key, as only the newest key auto-repeats. Its key-up may never reach us.
    repeating: Option<(u16, u32)>,
    /// That press was remapped, so what is typed instead repeats.
    repeats_remap: bool,
    /// Modifiers that Windows does not report as pressed although we saw them go down. That
    /// happens when another hook (e.g. of a virtual machine) keeps them for itself.
    unseen: [bool; MODIFIER_KEYS.len()],
    /// Physical Win keys that are down and kept from Windows.
    win: HashSet<u16>,
    /// Another key was pressed since Win went down, so its release does nothing.
    win_used: bool,
    last_event: u32,
}

impl Keys {
    fn action(&self, combo: KeyCombo) -> Option<&HotkeyAction> {
        self.bindings
            .get(&combo)
            .filter(|action| !(self.window_hotkeys_off && action.needs_tiles()))
    }

    /// What the combo does instead of its own function, if it is remapped. A remapped key without
    /// modifiers is so with any of them, which are then added: if A types B, Shift+A types Shift+B.
    /// The result is never remapped again, so two keys can be swapped.
    fn remapped(&self, (pressed, vk): KeyCombo) -> Option<Decision> {
        let (target, held) = match self.action((pressed, vk)) {
            Some(HotkeyAction::Remap(target)) => (target, Modifiers::NONE),
            Some(_) => return None,
            None => match self.bindings.get(&(Modifiers::NONE, vk)) {
                Some(HotkeyAction::Remap(target)) => (target, pressed),
                _ => return None,
            },
        };
        Some(self.type_instead(*target, held))
    }

    fn type_instead(&self, target: Option<KeyCombo>, held: Modifiers) -> Decision {
        let Some((modifiers, vk)) = target else {
            return Decision::Swallow;
        };
        if (modifiers, vk) == WIN_ALONE {
            return Decision::Return(WindowsAction::StartMenu);
        }
        let target = (modifiers.with(held), vk);
        // Possible only through held modifiers. Typing it may not reach us.
        match self.action(target) {
            Some(action) if !matches!(action, HotkeyAction::Remap(_)) => Decision::Fire {
                action: action.clone(),
                deliver: false,
            },
            _ => Decision::Return(WindowsAction::Type(target)),
        }
    }

    /// `is_down` is the state of a key according to Windows, before this event.
    fn on_key(
        &mut self,
        vk: u16,
        down: bool,
        time: u32,
        is_down: impl Fn(VIRTUAL_KEY) -> bool,
    ) -> Decision {
        let win_known = is_down(VK_LWIN) || is_down(VK_RWIN);
        let pressed = self.pressed_modifiers(time, is_down);
        self.last_event = time;

        if is_win(vk) {
            if let Some(decision) = self.on_win(vk, down, win_known) {
                return decision;
            }
        } else if down {
            self.win_used = true;
        }

        if let Some(i) = MODIFIER_KEYS.iter().position(|key| key.0 == vk) {
            self.unseen[i] = down;
            if down {
                self.repeating = None;
                self.hidden.clear();
                return Decision::Pass;
            }
            let is_shift = key_is_shift(vk);
            return if !is_shift && !self.hidden.is_empty() {
                self.hidden.clear();
                Decision::PassAfterMask
            } else {
                Decision::Pass
            };
        }
        if !down {
            if self.repeating.is_some_and(|(key, _)| key == vk) {
                self.repeating = None;
            }
            // A key-up alone does nothing in applications.
            let hidden = self.hidden.remove(&vk);
            return if self.fired.remove(&vk) {
                // Windows needs it only to know that Win or Alt was not pressed alone.
                if hidden && !win_known && !pressed.alt {
                    Decision::Swallow
                } else {
                    Decision::Deliver
                }
            } else {
                Decision::Pass
            };
        }
        // Auto-repeat: fire once per press, and do not type the character if the modifier
        // was released first.
        if let Some((key, last)) = self.repeating {
            if key == vk && time.wrapping_sub(last) <= REPEAT_WINDOW_MS {
                self.repeating = Some((vk, time));
                if self.repeats_remap {
                    return match self.remapped((pressed, vk)) {
                        Some(Decision::Return(WindowsAction::Type((modifiers, key))))
                            if !modifiers.win || win_key::may_repeat(key) =>
                        {
                            Decision::Return(WindowsAction::Type((modifiers, key)))
                        }
                        _ => Decision::Swallow,
                    };
                }
                return if self.is_kept_combo(vk, pressed, win_known) && win_key::may_repeat(vk) {
                    Decision::Return(WindowsAction::Combo(Combo::new(pressed, vk)))
                } else {
                    Decision::Swallow
                };
            }
        }
        self.repeating = None;
        self.fired.remove(&vk);
        self.hidden.remove(&vk);
        let remapped = self.remapped((pressed, vk));
        self.repeats_remap = remapped.is_some();
        if let Some(decision) = remapped {
            self.repeating = Some((vk, time));
            self.fired.insert(vk);
            self.hidden.insert(vk);
            return decision;
        }
        match self.action((pressed, vk)).cloned() {
            Some(action) => {
                self.repeating = Some((vk, time));
                self.fired.insert(vk);
                // Windows can match the combo only if it knows all the modifiers.
                let deliver = self.registered.contains(&(pressed, vk))
                    && !self.unseen.contains(&true)
                    && (win_known || !pressed.win);
                if deliver {
                    self.delivered = Some((vk, time));
                } else {
                    self.hidden.insert(vk);
                }
                Decision::Fire { action, deliver }
            }
            None if self.is_kept_combo(vk, pressed, win_known) => {
                self.repeating = Some((vk, time));
                self.fired.insert(vk);
                self.hidden.insert(vk);
                Decision::Return(WindowsAction::Combo(Combo::new(pressed, vk)))
            }
            None => Decision::Pass,
        }
    }

    /// For a mouse click at `time`. A held key repeats, so a Win key that was silent for long was
    /// probably released without us noticing.
    fn is_win_held(&self, time: u32, is_down: impl Fn(VIRTUAL_KEY) -> bool) -> bool {
        let silent = time.wrapping_sub(self.last_event) as i32;
        is_down(VK_LWIN)
            || is_down(VK_RWIN)
            || (!self.win.is_empty() && silent <= UNSEEN_MODIFIER_MS as i32)
    }

    /// `None` if the event must take the normal path.
    fn on_win(&mut self, vk: u16, down: bool, win_known: bool) -> Option<Decision> {
        if !down {
            // Its key-down reached Windows, so its key-up must as well.
            if !self.win.remove(&vk) {
                return None;
            }
            if !self.win.is_empty() || self.win_used {
                return Some(Decision::Swallow);
            }
            return Some(match self.bindings.get(&WIN_ALONE) {
                Some(HotkeyAction::Remap(target)) => self.type_instead(*target, Modifiers::NONE),
                _ => Decision::Return(WindowsAction::StartMenu),
            });
        }
        let is_needed = self.win_drags_windows
            || self.bindings.contains_key(&WIN_ALONE)
            || self.bindings.keys().any(|(modifiers, _)| modifiers.win);
        if win_known || !is_needed {
            return None;
        }
        if self.win.is_empty() {
            self.win_used = false;
        }
        self.win.insert(vk);
        self.repeating = None;
        Some(Decision::Swallow)
    }

    /// A combo Windows cannot see, as only we know that Win is down.
    fn is_kept_combo(&self, vk: u16, pressed: Modifiers, win_known: bool) -> bool {
        pressed.win && !win_known && !self.win.is_empty() && self.action((pressed, vk)).is_none()
    }

    /// The hook may have missed key-ups, so nothing is assumed to be down any more.
    fn forget_pressed_keys(&mut self) {
        self.win.clear();
        self.unseen = Default::default();
        self.repeating = None;
    }

    /// `WM_HOTKEY` arrived. Returns true if the hook has not run its action yet.
    fn on_registered_hotkey(&mut self, vk: u16, time: u32) -> bool {
        let already_fired = self.delivered.take().is_some_and(|(key, fired_at)| {
            key == vk && time.wrapping_sub(fired_at) <= REPEAT_WINDOW_MS
        });
        if !already_fired {
            self.repeating = Some((vk, time));
            self.repeats_remap = false;
        }
        !already_fired
    }

    fn pressed_modifiers(&mut self, time: u32, is_down: impl Fn(VIRTUAL_KEY) -> bool) -> Modifiers {
        if time.wrapping_sub(self.last_event) > UNSEEN_MODIFIER_MS {
            self.unseen = Default::default();
            self.win.clear();
        }
        let mut down = [false; MODIFIER_KEYS.len()];
        for (i, key) in MODIFIER_KEYS.into_iter().enumerate() {
            let known = is_down(key);
            // Once Windows knows about it, Windows is right about its release as well.
            self.unseen[i] &= !known;
            down[i] = known || self.unseen[i];
        }
        Modifiers::from_parts(
            down[0] || down[1],
            down[2] || down[3],
            down[4] || down[5],
            down[6] || down[7] || !self.win.is_empty(),
        )
    }
}

fn is_win(vk: u16) -> bool {
    vk == VK_LWIN.0 || vk == VK_RWIN.0
}

fn key_is_shift(vk: u16) -> bool {
    vk == VK_LSHIFT.0 || vk == VK_RSHIFT.0
}

struct HookState {
    keys: Keys,
    on_action: OnAction,
    /// To be carried out by [`KeyboardHook::run_windows_actions`].
    windows_actions: Vec<WindowsAction>,
    last_call: Option<Instant>,
}

thread_local! {
    /// The hook is called on the thread that installed it, so no lock is needed.
    static STATE: RefCell<Option<HookState>> = const { RefCell::new(None) };
}

/// The installed hook. Belongs to a thread that runs a message loop.
pub(super) struct KeyboardHook {
    handle: Option<HHOOK>,
}

impl KeyboardHook {
    pub fn install(on_action: OnAction) -> Self {
        STATE.with_borrow_mut(|state| {
            *state = Some(HookState {
                keys: Keys::default(),
                on_action,
                windows_actions: Vec::new(),
                last_call: None,
            })
        });
        let mut hook = Self { handle: None };
        hook.refresh();
        hook
    }

    pub fn is_installed(&self) -> bool {
        self.handle.is_some()
    }

    pub fn set_bindings(&self, bindings: HashMap<KeyCombo, HotkeyAction>) {
        STATE.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.keys.bindings = bindings;
            }
        });
    }

    pub fn set_win_drags_windows(&self, on: bool) {
        STATE.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.keys.win_drags_windows = on;
            }
        });
    }

    /// Whether Win is down, for a mouse event at `time`.
    pub fn is_win_held(time: u32) -> bool {
        STATE.with_borrow(|state| {
            state
                .as_ref()
                .is_some_and(|state| state.keys.is_win_held(time, is_down))
        })
    }

    /// The mouse used Win, so its release must not open the Start menu.
    pub fn use_win() {
        STATE.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.keys.win_used = true;
            }
        });
        // Windows opens it by itself if it knows about the key.
        if is_down(VK_LWIN) || is_down(VK_RWIN) {
            tap_mask_key();
        }
    }

    pub fn set_window_hotkeys(&self, on: bool) {
        STATE.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.keys.window_hotkeys_off = !on;
            }
        });
    }

    pub fn set_registered(&self, combos: HashSet<KeyCombo>) {
        STATE.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.keys.registered = combos;
            }
        });
    }

    /// Call for every `WM_HOTKEY`. Returns true if its action must run, i.e. the hook did not
    /// see the key. It also stops the hook from firing on the auto-repeats of that key.
    pub fn on_registered_hotkey(&self, vk: u16, time: u32) -> bool {
        STATE.with_borrow_mut(|state| {
            state
                .as_mut()
                .is_none_or(|state| state.keys.on_registered_hotkey(vk, time))
        })
    }

    /// Call when keys may have been released without the hook noticing.
    pub fn forget_pressed_keys() {
        STATE.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.keys.forget_pressed_keys();
            }
        });
    }

    /// Call after [`WM_WINDOWS_ACTION`]. Not done inside the hook, which must return at once.
    pub fn run_windows_actions(&self) {
        let actions = STATE.with_borrow_mut(|state| {
            state
                .as_mut()
                .map(|state| std::mem::take(&mut state.windows_actions))
                .unwrap_or_default()
        });
        for action in actions {
            match action {
                WindowsAction::StartMenu => win_key::open_start_menu(),
                WindowsAction::Combo(combo) if win_key::is_lock(combo) => {
                    win_key::lock();
                    Self::forget_pressed_keys();
                }
                WindowsAction::Type((modifiers, vk))
                    if win_key::is_lock(Combo::new(modifiers, vk)) =>
                {
                    win_key::lock();
                    Self::forget_pressed_keys();
                }
                WindowsAction::Type(target) => remap::send(target, is_down),
                WindowsAction::Combo(combo) => {
                    if !win_key::send(combo) {
                        debug!("synthetic input was dropped");
                        win_key::run_directly(combo);
                    }
                }
            }
        }
    }

    /// Puts the hook in front of the hooks other programs have installed since.
    pub fn refresh(&mut self) {
        let busy = STATE.with_borrow(|state| {
            state
                .as_ref()
                .and_then(|state| state.last_call)
                .is_some_and(|last| last.elapsed() < BUSY)
        });
        if busy {
            return;
        }
        // SAFETY: `hook_proc` has the required signature and lives as long as the process.
        match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), HINSTANCE::default(), 0) }
        {
            // New one first, so there is no gap. No messages are handled in between, so a
            // key cannot be seen by both.
            Ok(new) => {
                if let Some(old) = self.handle.replace(new) {
                    unhook(old);
                }
            }
            Err(e) => warn!("failed to install the keyboard hook: {e}"),
        }
    }
}

impl Drop for KeyboardHook {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            unhook(handle);
        }
        STATE.with_borrow_mut(|state| *state = None);
    }
}

fn unhook(handle: HHOOK) {
    // SAFETY: no memory preconditions. Fails if Windows already dropped the hook: fine.
    let _ = unsafe { UnhookWindowsHookEx(handle) };
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, `lparam` points to a KBDLLHOOKSTRUCT valid during the call.
        let event = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        match handle_key(wparam.0 as u32, event) {
            Outcome::NextHook => {}
            // Without CallNextHookEx, older hooks do not see the key.
            Outcome::Windows => return LRESULT(0),
            Outcome::Nobody => return LRESULT(1),
        }
    }
    // SAFETY: forwards the arguments received from Windows.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Who gets the event after us.
enum Outcome {
    NextHook,
    Windows,
    Nobody,
}

fn handle_key(message: u32, event: &KBDLLHOOKSTRUCT) -> Outcome {
    let down = match message {
        WM_KEYDOWN | WM_SYSKEYDOWN => true,
        WM_KEYUP | WM_SYSKEYUP => false,
        _ => return Outcome::NextHook,
    };
    let vk = event.vkCode as u16;
    if event.dwExtraInfo == OWN_INPUT {
        return Outcome::NextHook;
    }
    if vk == MASK_KEY.0 {
        return Outcome::NextHook;
    }
    if down && vk == VK_ESCAPE.0 && window_drag::cancel() {
        return Outcome::Nobody;
    }

    // The borrow ends here: `SendInput` below calls this hook again.
    let decision = STATE.with(|state| {
        let mut state = state.try_borrow_mut().ok()?;
        let state = state.as_mut()?;
        state.last_call = Some(Instant::now());
        let mut decision = state.keys.on_key(vk, down, event.time, is_down);
        if let Decision::Return(WindowsAction::Combo(combo)) = &mut decision {
            combo.scan_code = event.scanCode as u16;
            combo.extended = event.flags.contains(LLKHF_EXTENDED);
        }
        // Keys typed without Win are private, unless they belong to one of our combos.
        if decision != Decision::Pass || is_win(vk) || is_down(VK_LWIN) || is_down(VK_RWIN) {
            debug!(
                "key {vk:#04x} {} -> {decision:?}",
                if down { "down" } else { "up" }
            );
        }
        if let Decision::Return(action) = decision {
            state.windows_actions.push(action);
        }
        Some((decision, Rc::clone(&state.on_action)))
    });
    let Some((decision, on_action)) = decision else {
        return Outcome::NextHook;
    };
    match decision {
        Decision::Pass => Outcome::NextHook,
        Decision::Deliver => Outcome::Windows,
        Decision::Swallow => Outcome::Nobody,
        Decision::Return(_) => {
            // SAFETY: posting to the current thread has no memory preconditions.
            if let Err(e) = unsafe {
                PostThreadMessageW(
                    GetCurrentThreadId(),
                    WM_WINDOWS_ACTION,
                    WPARAM(0),
                    LPARAM(0),
                )
            } {
                warn!("failed to hand a Win combo to Windows: {e}");
            }
            Outcome::Nobody
        }
        Decision::PassAfterMask => {
            tap_mask_key();
            Outcome::NextHook
        }
        Decision::Fire { action, deliver } => {
            on_action(action);
            if deliver {
                Outcome::Windows
            } else {
                Outcome::Nobody
            }
        }
    }
}

fn tap_mask_key() {
    let event = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: MASK_KEY,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs = [event(Default::default()), event(KEYEVENTF_KEYUP)];
    // SAFETY: `inputs` is a valid slice of initialized values.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        warn!("failed to send the mask key");
    }
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    // SAFETY: no preconditions. The high bit (sign) means pressed.
    unsafe { GetAsyncKeyState(key.0.into()) < 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkeys::WindowCommand;
    use crate::tiling::Side;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_LEFT;

    const WIN: Modifiers = Modifiers {
        win: true,
        ..Modifiers::NONE
    };
    const KEY_1: u16 = b'1' as u16;
    const KEY_2: u16 = b'2' as u16;
    const KEY_E: u16 = b'E' as u16;

    fn keys() -> Keys {
        Keys {
            bindings: HashMap::from([
                ((WIN, KEY_1), HotkeyAction::SwitchWorkspace(1)),
                ((WIN, KEY_2), HotkeyAction::SwitchWorkspace(2)),
            ]),
            ..Default::default()
        }
    }

    fn fire(workspace: u32) -> Decision {
        Decision::Fire {
            action: HotkeyAction::SwitchWorkspace(workspace),
            deliver: false,
        }
    }

    fn win(key: VIRTUAL_KEY) -> bool {
        key == VK_LWIN
    }

    fn none(_: VIRTUAL_KEY) -> bool {
        false
    }

    #[test]
    fn modifiers_other_than_win_are_never_swallowed() {
        let mut keys = keys();
        for key in MODIFIER_KEYS.into_iter().filter(|key| !is_win(key.0)) {
            assert_eq!(keys.on_key(key.0, true, 0, none), Decision::Pass);
            assert_eq!(keys.on_key(key.0, false, 1, none), Decision::Pass);
        }
    }

    #[test]
    fn several_combos_in_one_win_press() {
        let mut keys = keys();
        assert_eq!(keys.on_key(KEY_1, true, 0, win), fire(1));
        assert_eq!(keys.on_key(KEY_1, false, 1, win), Decision::Deliver);
        assert_eq!(keys.on_key(KEY_E, true, 2, win), Decision::Pass);
        assert_eq!(keys.on_key(KEY_E, false, 3, win), Decision::Pass);
        assert_eq!(keys.on_key(KEY_2, true, 4, win), fire(2));
    }

    #[test]
    fn main_key_alone_and_other_modifiers_pass() {
        let mut keys = keys();
        assert_eq!(keys.on_key(KEY_1, true, 0, none), Decision::Pass);
        assert_eq!(keys.on_key(KEY_1, false, 1, none), Decision::Pass);
        let win_shift = |key| key == VK_LWIN || key == VK_RSHIFT;
        assert_eq!(keys.on_key(KEY_1, true, 2, win_shift), Decision::Pass);
    }

    #[test]
    fn held_key_fires_once_and_is_not_typed_after_win_is_released() {
        let mut keys = keys();
        assert_eq!(keys.on_key(KEY_1, true, 0, win), fire(1));
        assert_eq!(keys.on_key(KEY_1, true, 1_000, win), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_1, true, 1_030, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_1, false, 1_060, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_1, true, 1_100, none), Decision::Pass);
    }

    #[test]
    fn missed_key_up_recovers() {
        let mut keys = keys();
        assert_eq!(keys.on_key(KEY_1, true, 0, win), fire(1));
        assert_eq!(keys.on_key(KEY_1, true, 5_000, win), fire(1));
        assert_eq!(keys.on_key(KEY_1, true, 10_000, none), Decision::Pass);
    }

    #[test]
    fn quick_second_press_fires_when_the_key_up_was_missed() {
        // Win+1 focuses an elevated window, which hides the key-up. Win+2 is handled there
        // by `RegisterHotKey` and leads back to a normal window.
        let mut keys = keys();
        assert_eq!(keys.on_key(KEY_1, true, 0, win), fire(1));
        assert!(keys.on_registered_hotkey(KEY_2, 300));
        assert_eq!(keys.on_key(KEY_2, true, 600, win), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_2, false, 610, win), Decision::Pass);
        assert_eq!(keys.on_key(KEY_1, true, 700, win), fire(1));
        assert_eq!(keys.on_key(KEY_1, false, 710, win), Decision::Deliver);
    }

    #[test]
    fn registered_combo_is_delivered_and_runs_once() {
        let mut keys = keys();
        keys.registered.insert((WIN, KEY_1));
        let fired = Decision::Fire {
            action: HotkeyAction::SwitchWorkspace(1),
            deliver: true,
        };
        assert_eq!(keys.on_key(KEY_1, true, 0, win), fired);
        assert!(!keys.on_registered_hotkey(KEY_1, 1));
        assert_eq!(keys.on_key(KEY_1, true, 300, win), Decision::Swallow);
        // Released in the "wrong" order: Windows already knows the combo.
        assert_eq!(keys.on_key(VK_LWIN.0, false, 310, win), Decision::Pass);
        assert_eq!(keys.on_key(KEY_1, false, 320, none), Decision::Deliver);
        // The hook misses the next press.
        assert!(keys.on_registered_hotkey(KEY_1, 400));
    }

    #[test]
    fn registered_combo_is_swallowed_if_windows_does_not_know_the_modifier() {
        let mut keys = keys();
        keys.registered.insert((WIN, KEY_1));
        keys.on_key(VK_LWIN.0, true, 0, none);
        assert_eq!(keys.on_key(KEY_1, true, 10, none), fire(1));
    }

    #[test]
    fn mask_is_needed_only_when_win_is_released_first() {
        let mut keys = keys();
        assert_eq!(keys.on_key(KEY_1, true, 0, win), fire(1));
        assert_eq!(keys.on_key(KEY_1, false, 10, win), Decision::Deliver);
        assert_eq!(keys.on_key(VK_LWIN.0, false, 20, win), Decision::Pass);

        assert_eq!(keys.on_key(KEY_1, true, 100, win), fire(1));
        assert_eq!(
            keys.on_key(VK_LWIN.0, false, 110, win),
            Decision::PassAfterMask
        );
        assert_eq!(keys.on_key(KEY_1, false, 120, none), Decision::Deliver);

        // Win alone after a missed key-up still opens the Start menu.
        assert_eq!(keys.on_key(KEY_1, true, 200, win), fire(1));
        assert_eq!(keys.on_key(VK_LWIN.0, true, 300, win), Decision::Pass);
        assert_eq!(keys.on_key(VK_LWIN.0, false, 310, win), Decision::Pass);
    }

    #[test]
    fn overlapping_keys_deliver_both_key_ups() {
        let mut keys = keys();
        assert_eq!(keys.on_key(KEY_1, true, 0, win), fire(1));
        assert_eq!(keys.on_key(KEY_2, true, 10, win), fire(2));
        assert_eq!(keys.on_key(KEY_1, false, 20, win), Decision::Deliver);
        assert_eq!(keys.on_key(KEY_2, true, 300, win), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_2, false, 310, win), Decision::Deliver);
    }

    fn returned(vk: u16, modifiers: Modifiers) -> Decision {
        Decision::Return(WindowsAction::Combo(Combo::new(modifiers, vk)))
    }

    #[test]
    fn win_is_kept_and_our_combos_leave_no_trace_in_any_release_order() {
        let mut keys = keys();
        assert_eq!(keys.on_key(VK_LWIN.0, true, 0, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_1, true, 10, none), fire(1));
        assert_eq!(keys.on_key(KEY_1, false, 20, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_2, true, 30, none), fire(2));
        // Win first, then the digit.
        assert_eq!(keys.on_key(VK_LWIN.0, false, 40, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_2, true, 50, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_2, false, 60, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_2, true, 70, none), Decision::Pass);
    }

    #[test]
    fn win_alone_opens_the_start_menu_once() {
        let mut keys = keys();
        for time in [0, 500, 530] {
            assert_eq!(keys.on_key(VK_LWIN.0, true, time, none), Decision::Swallow);
        }
        assert_eq!(
            keys.on_key(VK_LWIN.0, false, 600, none),
            Decision::Return(WindowsAction::StartMenu)
        );
    }

    #[test]
    fn window_hotkeys_that_are_off_belong_to_windows() {
        let left = VK_LEFT.0;
        let action = HotkeyAction::Window(WindowCommand::Focus(Side::Left));
        let mut keys = keys();
        keys.bindings.insert((WIN, left), action.clone());
        keys.on_key(VK_LWIN.0, true, 0, none);
        assert_eq!(
            keys.on_key(left, true, 10, none),
            Decision::Fire {
                action,
                deliver: false
            }
        );
        keys.on_key(left, false, 20, none);

        keys.window_hotkeys_off = true;
        assert_eq!(keys.on_key(left, true, 30, none), returned(left, WIN));
        keys.on_key(left, false, 40, none);
        assert_eq!(keys.on_key(KEY_1, true, 50, none), fire(1));
    }

    const SPACE: u16 = b' ' as u16;

    fn types(target: KeyCombo) -> Decision {
        Decision::Return(WindowsAction::Type(target))
    }

    fn remaps(list: &[(KeyCombo, Option<KeyCombo>)]) -> Keys {
        let mut keys = Keys::default();
        for (from, to) in list {
            keys.bindings.insert(*from, HotkeyAction::Remap(*to));
        }
        keys
    }

    #[test]
    fn start_menu_moves_to_another_hotkey() {
        let mut keys = remaps(&[((WIN, SPACE), Some(WIN_ALONE)), (WIN_ALONE, None)]);
        assert_eq!(keys.on_key(VK_LWIN.0, true, 0, none), Decision::Swallow);
        assert_eq!(keys.on_key(VK_LWIN.0, false, 10, none), Decision::Swallow);
        keys.on_key(VK_LWIN.0, true, 20, none);
        assert_eq!(
            keys.on_key(SPACE, true, 30, none),
            Decision::Return(WindowsAction::StartMenu)
        );
        // Holding it does not open and close the menu.
        assert_eq!(keys.on_key(SPACE, true, 600, none), Decision::Swallow);
        assert_eq!(keys.on_key(SPACE, false, 610, none), Decision::Swallow);
        // Other combos still go to Windows.
        assert_eq!(keys.on_key(KEY_E, true, 620, none), returned(KEY_E, WIN));
    }

    #[test]
    fn win_alone_types_another_combo_only_if_it_was_not_used() {
        let mut keys = remaps(&[(WIN_ALONE, Some((WIN, SPACE)))]);
        keys.on_key(VK_LWIN.0, true, 0, none);
        assert_eq!(keys.on_key(VK_LWIN.0, false, 10, none), types((WIN, SPACE)));
        keys.on_key(VK_LWIN.0, true, 20, none);
        assert_eq!(keys.on_key(KEY_E, true, 30, none), returned(KEY_E, WIN));
        keys.on_key(KEY_E, false, 40, none);
        assert_eq!(keys.on_key(VK_LWIN.0, false, 50, none), Decision::Swallow);
    }

    #[test]
    fn remapped_key_repeats_and_is_never_seen() {
        let (from, to) = ((Modifiers::NONE, KEY_1), (Modifiers::NONE, KEY_2));
        // Swapped keys do not go round in circles.
        let mut keys = remaps(&[(from, Some(to)), (to, Some(from))]);
        assert_eq!(keys.on_key(KEY_1, true, 0, none), types(to));
        assert_eq!(keys.on_key(KEY_1, true, 500, none), types(to));
        assert_eq!(keys.on_key(KEY_1, false, 510, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_2, true, 520, none), types(from));

        let mut keys = remaps(&[(from, None)]);
        for time in [0, 500] {
            assert_eq!(keys.on_key(KEY_1, true, time, none), Decision::Swallow);
        }
        assert_eq!(keys.on_key(KEY_1, false, 510, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_2, true, 520, none), Decision::Pass);
    }

    #[test]
    fn remapped_key_keeps_held_modifiers() {
        let (one, two) = ((Modifiers::NONE, KEY_1), (Modifiers::NONE, KEY_2));
        let shift = Modifiers {
            shift: true,
            ..Modifiers::NONE
        };
        let mut keys = remaps(&[(one, Some(two)), (two, Some(one)), ((WIN, KEY_E), None)]);
        keys.bindings
            .insert((WIN, KEY_2), HotkeyAction::SwitchWorkspace(2));
        let shift_down = |key| key == VK_LSHIFT;
        assert_eq!(
            keys.on_key(KEY_1, true, 0, shift_down),
            types((shift, KEY_2))
        );
        keys.on_key(KEY_1, false, 10, shift_down);

        // Our hotkeys come first, also if the remap leads to one.
        assert_eq!(keys.on_key(KEY_2, true, 20, win), fire(2));
        // Nothing is typed if Win is released before the key.
        assert_eq!(keys.on_key(KEY_2, true, 500, none), Decision::Swallow);
        keys.on_key(KEY_2, false, 510, none);
        assert_eq!(keys.on_key(KEY_1, true, 520, win), fire(2));
        keys.on_key(KEY_1, false, 530, win);

        // A remapped combo says nothing about the key itself.
        assert_eq!(keys.on_key(KEY_E, true, 540, win), Decision::Swallow);
        keys.on_key(KEY_E, false, 550, win);
        assert_eq!(keys.on_key(KEY_E, true, 560, none), Decision::Pass);

        let mut keys = remaps(&[(one, None)]);
        assert_eq!(keys.on_key(KEY_1, true, 0, shift_down), Decision::Swallow);
    }

    #[test]
    fn win_is_held_for_the_mouse_until_released_or_silent() {
        let mut keys = Keys {
            win_drags_windows: true,
            ..Default::default()
        };
        assert!(!keys.is_win_held(0, none));
        assert!(keys.is_win_held(0, win));
        // Kept from Windows although no hotkey uses it.
        assert_eq!(keys.on_key(VK_LWIN.0, true, 1_000, none), Decision::Swallow);
        assert!(keys.is_win_held(990, none));
        assert!(keys.is_win_held(2_000, none));
        assert!(!keys.is_win_held(1_001 + UNSEEN_MODIFIER_MS, none));
        keys.on_key(VK_LWIN.0, false, 2_000, none);
        assert!(!keys.is_win_held(2_001, none));
    }

    #[test]
    fn other_win_combos_are_returned_and_win_can_go_on() {
        let mut keys = keys();
        keys.on_key(VK_LWIN.0, true, 0, none);
        assert_eq!(keys.on_key(KEY_E, true, 10, none), returned(KEY_E, WIN));
        assert_eq!(keys.on_key(KEY_E, true, 500, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_E, false, 510, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_1, true, 520, none), fire(1));
        assert_eq!(keys.on_key(KEY_1, false, 530, none), Decision::Swallow);
        assert_eq!(keys.on_key(VK_LWIN.0, false, 540, none), Decision::Swallow);
        assert_eq!(keys.on_key(KEY_E, true, 550, none), Decision::Pass);

        // Shift is not kept, and holding an arrow repeats.
        let shift = |key| key == VK_LSHIFT;
        let win_shift = Modifiers { shift: true, ..WIN };
        let left = VK_LEFT.0;
        keys.on_key(VK_LWIN.0, true, 600, none);
        assert_eq!(keys.on_key(VK_LSHIFT.0, true, 610, none), Decision::Pass);
        assert_eq!(
            keys.on_key(left, true, 620, shift),
            returned(left, win_shift)
        );
        assert_eq!(
            keys.on_key(left, true, 900, shift),
            returned(left, win_shift)
        );
    }

    #[test]
    fn win_is_untouched_when_no_hotkey_uses_it() {
        let mut keys = Keys::default();
        assert_eq!(keys.on_key(VK_LWIN.0, true, 0, none), Decision::Pass);
        assert_eq!(keys.on_key(KEY_E, true, 10, win), Decision::Pass);
        assert_eq!(keys.on_key(VK_LWIN.0, false, 20, win), Decision::Pass);
    }

    #[test]
    fn win_known_to_windows_is_also_released_there() {
        // Pressed while an elevated window had the focus: the hook sees only the repeats.
        let mut keys = keys();
        assert_eq!(keys.on_key(VK_LWIN.0, true, 0, win), Decision::Pass);
        assert_eq!(keys.on_key(KEY_E, true, 10, win), Decision::Pass);
        assert_eq!(keys.on_key(VK_LWIN.0, false, 20, win), Decision::Pass);
    }

    #[test]
    fn missed_win_up_is_forgotten() {
        let mut keys = keys();
        keys.on_key(VK_LWIN.0, true, 0, none);
        keys.forget_pressed_keys();
        assert_eq!(keys.on_key(KEY_1, true, 10, none), Decision::Pass);

        keys.on_key(VK_LWIN.0, true, 100, none);
        assert_eq!(keys.on_key(KEY_1, true, 20_000, none), Decision::Pass);
    }

    #[test]
    fn win_kept_by_another_hook_still_counts() {
        let mut keys = keys();
        keys.on_key(VK_LWIN.0, true, 0, none);
        assert_eq!(keys.on_key(KEY_1, true, 10, none), fire(1));
        keys.on_key(KEY_1, false, 20, none);
        keys.on_key(VK_LWIN.0, false, 30, none);
        assert_eq!(keys.on_key(KEY_1, true, 40, none), Decision::Pass);
    }
}
