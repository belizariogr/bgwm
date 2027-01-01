//! Global hotkeys. Our combos always win, whoever registered them first or asks for them
//! later, and no other program is ever closed or restarted for that.
//!
//! Two mechanisms work together, and an action never runs twice for one press:
//!
//! 1. [`super::hook`] sees the keys before Windows looks up the owner of a combo.
//! 2. `RegisterHotKey` covers what a hook cannot see: elevated windows. It needs the combo to
//!    be free, so Explorer is asked to leave ours alone (see [`super::explorer_keys`]).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crossbeam_channel::{Receiver, Sender};
use thiserror::Error;
use tracing::{debug, info, warn};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, MOD_WIN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetMessageW, PeekMessageW, PostThreadMessageW, SetTimer, MSG, PM_NOREMOVE, WM_APP, WM_HOTKEY,
    WM_TIMER,
};

use super::hook::{KeyboardHook, OnAction, MASK_ID, MASK_KEY, WM_WINDOWS_ACTION};
use super::registry::{HotkeyApi, KeyCombo, Registry};
use super::window_drag::{MouseHook, OnDrag};
use super::{explorer_keys, foreground, Hotkey, HotkeyAction, Modifiers};
use crate::window_tracking::{is_process_elevated, AppWindowEvent};

pub type HotkeyBindings = Vec<(Hotkey, HotkeyAction)>;

/// Tells the engine thread to read its command channel.
const WM_COMMAND_PENDING: u32 = WM_APP + 1;
/// How often the hook goes back to the front and refused combos are tried again. Windows
/// does not notify when another program installs a hook or releases a combo.
const REFRESH_INTERVAL_MS: u32 = 1_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyEvent {
    /// Bindings owned by something else (empty = all good). They work, except while an
    /// elevated window has focus.
    Unavailable(Vec<String>),
}

#[derive(Debug, Error)]
pub enum HotkeyEngineError {
    #[error("hotkey thread did not start: {0}")]
    Thread(String),
}

enum Command {
    Apply(HotkeyBindings),
    WindowHotkeys(bool),
    DragWithWin(bool),
    Quit,
}

pub struct HotkeyEngine {
    commands: Sender<Command>,
    events: Receiver<HotkeyEvent>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl HotkeyEngine {
    pub fn start(
        bindings: HotkeyBindings,
        on_action: impl Fn(HotkeyAction) + Send + 'static,
        on_drag: impl Fn(AppWindowEvent) + Send + 'static,
    ) -> Result<Self, HotkeyEngineError> {
        let (commands, command_rx) = crossbeam_channel::unbounded();
        let (event_tx, events) = crossbeam_channel::unbounded();
        let (ready_tx, ready_rx) = crossbeam_channel::bounded(1);

        let thread = std::thread::Builder::new()
            .name("hotkeys".into())
            .spawn(move || {
                let mut msg = MSG::default();
                // SAFETY: `msg` is a valid out pointer. This call creates the message
                // queue, so posts made after `ready_tx` cannot be lost.
                let thread_id = unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    GetCurrentThreadId()
                };
                let _ = ready_tx.send(thread_id);

                // Under load, a late hook lets Windows run its own shortcut.
                // SAFETY: the pseudo-handle of the current thread is always valid.
                if let Err(e) =
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) }
                {
                    warn!("failed to raise the hotkey thread priority: {e}");
                }
                register_mask_hotkeys();
                foreground::start();

                let on_action: OnAction = Rc::new(on_action);
                let on_drag: OnDrag = Arc::new(Mutex::new(on_drag));
                let mut engine = EngineThread {
                    hook: KeyboardHook::install(Rc::clone(&on_action)),
                    registry: Registry::default(),
                    events: event_tx,
                    mouse: None,
                    on_drag,
                    on_action,
                };
                engine.apply(bindings);
                // SAFETY: thread timer without callback; it only posts WM_TIMER here.
                if unsafe { SetTimer(None, 0, REFRESH_INTERVAL_MS, None) } == 0 {
                    warn!("failed to create the hotkey refresh timer");
                }
                engine.run(&command_rx);
                engine.registry.clear(&mut Win32);
            })
            .map_err(|e| HotkeyEngineError::Thread(e.to_string()))?;

        let thread_id = ready_rx
            .recv()
            .map_err(|e| HotkeyEngineError::Thread(e.to_string()))?;

        Ok(Self {
            commands,
            events,
            thread_id,
            thread: Some(thread),
        })
    }

    pub fn events(&self) -> &Receiver<HotkeyEvent> {
        &self.events
    }

    /// Replaces all bindings. Does not block; the result arrives as events.
    pub fn update(&self, bindings: HotkeyBindings) {
        self.send(Command::Apply(bindings));
    }

    /// Whether dragging a window from anywhere with Win held moves it.
    pub fn set_drag_with_win(&self, on: bool) {
        self.send(Command::DragWithWin(on));
    }

    /// While off, the combos of window hotkeys go to Windows.
    pub fn set_window_hotkeys(&self, on: bool) {
        self.send(Command::WindowHotkeys(on));
    }

    fn send(&self, command: Command) {
        if self.commands.send(command).is_err() {
            warn!("hotkey thread is gone");
            return;
        }
        // SAFETY: posting to a thread id has no memory preconditions.
        if let Err(e) =
            unsafe { PostThreadMessageW(self.thread_id, WM_COMMAND_PENDING, WPARAM(0), LPARAM(0)) }
        {
            warn!("failed to wake hotkey thread: {e}");
        }
    }
}

impl Drop for HotkeyEngine {
    fn drop(&mut self) {
        self.send(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct EngineThread {
    hook: KeyboardHook,
    registry: Registry,
    events: Sender<HotkeyEvent>,
    on_action: OnAction,
    /// Only while windows can be dragged with Win.
    mouse: Option<MouseHook>,
    on_drag: OnDrag,
}

impl EngineThread {
    fn run(&mut self, commands: &Receiver<Command>) {
        let mut msg = MSG::default();
        // SAFETY: `msg` is a valid out pointer. The hook is called inside GetMessageW.
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            match msg.message {
                WM_HOTKEY => {
                    // The high word of lParam is the main key.
                    let vk = (msg.lParam.0 >> 16) as u16;
                    if vk == MASK_KEY.0 {
                        continue;
                    }
                    if !self.hook.on_registered_hotkey(vk, msg.time) {
                        continue;
                    }
                    if let Some(action) = self.registry.action(msg.wParam.0 as i32) {
                        debug!("registered hotkey: {action:?}");
                        (self.on_action)(action.clone());
                    }
                }
                WM_TIMER => {
                    self.hook.refresh();
                    if let Some(mouse) = &mut self.mouse {
                        mouse.refresh();
                    }
                    if self.registry.claim(&mut Win32) {
                        self.report();
                    }
                }
                WM_WINDOWS_ACTION => self.hook.run_windows_actions(),
                WM_COMMAND_PENDING => {
                    // Only the newest bindings matter.
                    let mut newest = None;
                    while let Ok(command) = commands.try_recv() {
                        match command {
                            Command::Apply(bindings) => newest = Some(bindings),
                            Command::WindowHotkeys(on) => {
                                self.hook.set_window_hotkeys(on);
                                if self.registry.set_window_hotkeys(&mut Win32, on) {
                                    self.report();
                                } else {
                                    self.hook.set_registered(self.registry.registered_combos());
                                }
                            }
                            Command::DragWithWin(on) => {
                                self.hook.set_win_drags_windows(on);
                                if !on {
                                    self.mouse = None;
                                } else if self.mouse.is_none() {
                                    self.mouse = Some(MouseHook::install(self.on_drag.clone()));
                                }
                            }
                            Command::Quit => return,
                        }
                    }
                    if let Some(bindings) = newest {
                        self.apply(bindings);
                    }
                }
                _ => {}
            }
        }
    }

    fn apply(&mut self, mut bindings: HotkeyBindings) {
        let mut by_combo = HashMap::new();
        for (hotkey, action) in &bindings {
            by_combo
                .entry((hotkey.modifiers, hotkey.key.0))
                .or_insert_with(|| action.clone());
        }
        self.hook.set_bindings(by_combo);

        // A registered combo would also catch the keys that another remap types.
        bindings.retain(|(_, action)| !matches!(action, HotkeyAction::Remap(_)));
        self.registry.apply(&mut Win32, bindings);
        if let Err(e) =
            explorer_keys::sync(&self.registry.combos(), &self.registry.missing_combos())
        {
            warn!("{e}");
        }
        self.report();
    }

    fn report(&self) {
        self.hook.set_registered(self.registry.registered_combos());
        let missing = self.registry.missing_names();
        info!(
            "hotkeys applied (hook installed: {}), registered by others: {missing:?}",
            self.hook.is_installed()
        );
        // An elevated hook sees every key, so nothing is lost to the other owners.
        let blocks_all =
            self.hook.is_installed() && is_process_elevated(std::process::id()) == Some(true);
        let missing = if blocks_all { Vec::new() } else { missing };
        let _ = self.events.send(HotkeyEvent::Unavailable(missing));
    }
}

/// The hook taps [`MASK_KEY`] while modifiers are held. Owning those combos keeps the tap
/// away from applications.
fn register_mask_hotkeys() {
    for bits in 0..16 {
        let modifiers =
            Modifiers::from_parts(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
        if (modifiers.win || modifiers.alt)
            && !Win32.register(MASK_ID + bits, (modifiers, MASK_KEY.0))
        {
            warn!("failed to register the mask key with {modifiers:?}");
        }
    }
}

/// Hotkeys belong to the calling thread, so this is only used on the engine thread.
struct Win32;

impl HotkeyApi for Win32 {
    fn register(&mut self, id: i32, (modifiers, key): KeyCombo) -> bool {
        // SAFETY: a null window makes WM_HOTKEY arrive in this thread's queue.
        unsafe { RegisterHotKey(HWND::default(), id, native_modifiers(modifiers), key.into()) }
            .is_ok()
    }

    fn unregister(&mut self, id: i32) {
        // SAFETY: no memory preconditions; `id` was registered by this thread.
        if let Err(e) = unsafe { UnregisterHotKey(HWND::default(), id) } {
            warn!("failed to unregister hotkey: {e}");
        }
    }
}

fn native_modifiers(modifiers: Modifiers) -> HOT_KEY_MODIFIERS {
    // NOREPEAT: holding a combo fires it once.
    let mut native = MOD_NOREPEAT;
    for (pressed, flag) in [
        (modifiers.win, MOD_WIN),
        (modifiers.ctrl, MOD_CONTROL),
        (modifiers.alt, MOD_ALT),
        (modifiers.shift, MOD_SHIFT),
    ] {
        if pressed {
            native |= flag;
        }
    }
    native
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_modifiers_match_the_combo() {
        let hotkey = Hotkey::parse("Win+Shift+6").unwrap();
        assert_eq!(
            native_modifiers(hotkey.modifiers),
            MOD_NOREPEAT | MOD_WIN | MOD_SHIFT
        );
    }
}
