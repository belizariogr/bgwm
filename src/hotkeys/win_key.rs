//! Gives Windows back what belongs to it while the hook keeps the Win key.
//!
//! - Win alone: the taskbar is asked to open the Start menu. No synthetic input involved.
//! - Win + a key that is not ours: the whole combo is sent at once, Win release included, so
//!   Win can never stay pressed.
//! - Some programs (e.g. anti-cheat) silently drop synthetic input. That is noticed, and the
//!   most common combos are then done directly.

use std::mem::size_of;
use std::time::{Duration, Instant};

use tracing::{debug, warn};
use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_DOWN, VK_LEFT, VK_LWIN, VK_RIGHT,
    VK_TAB, VK_UP,
};
use windows::Win32::UI::Shell::{IShellDispatch5, Shell, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetForegroundWindow, IsZoomed, PeekMessageW, PostMessageW, PostThreadMessageW,
    ShowWindowAsync, MSG, PM_REMOVE, SC_TASKLIST, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE,
    SW_SHOWNORMAL, WM_HOTKEY, WM_SYSCOMMAND,
};

use super::hook::{MASK_ID, MASK_KEY};
use super::registry::KeyCombo;
use super::Modifiers;
use crate::virtual_desktop;

/// Marks our own synthetic keys, so the hook lets them through.
pub(super) const OWN_INPUT: usize = 0x4247_574D;

/// Normally it takes less than 1 ms.
const ARRIVAL_TIMEOUT: Duration = Duration::from_millis(40);

/// What Windows must do, decided by the hook and carried out right after it returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum WindowsAction {
    StartMenu,
    Combo(Combo),
    /// Another combo than the one that was pressed.
    Type(KeyCombo),
}

/// Win + `vk`. The other modifiers are really pressed, so they are not sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Combo {
    pub modifiers: Modifiers,
    pub vk: u16,
    pub scan_code: u16,
    pub extended: bool,
}

impl Combo {
    pub fn new(modifiers: Modifiers, vk: u16) -> Self {
        Self {
            modifiers,
            vk,
            scan_code: 0,
            extended: false,
        }
    }
}

/// Moves the focus or sizes windows step by step, so it makes sense to hold the key.
pub(super) fn may_repeat(vk: u16) -> bool {
    const PLUS: u16 = 0xBB;
    const MINUS: u16 = 0xBD;
    [
        VK_LEFT.0, VK_RIGHT.0, VK_UP.0, VK_DOWN.0, VK_TAB.0, PLUS, MINUS,
    ]
    .contains(&vk)
}

/// Closes it if it is open, like the Win key.
pub(super) fn open_start_menu() {
    // SAFETY: the strings are static, and posting a message has no memory preconditions.
    let result = unsafe {
        FindWindowW(w!("Shell_TrayWnd"), None).and_then(|taskbar| {
            PostMessageW(
                taskbar,
                WM_SYSCOMMAND,
                WPARAM(SC_TASKLIST as usize),
                LPARAM(0),
            )
        })
    };
    if let Err(e) = result {
        warn!("failed to open the Start menu: {e}");
    }
}

/// Returns false if the combo was dropped. `SendInput` does not tell that, so the private
/// mask hotkey goes first: its `WM_HOTKEY` proves that Windows handled our keys.
/// Must be called on the thread that registered it.
pub(super) fn send(combo: Combo) -> bool {
    let extended = if combo.extended {
        KEYEVENTF_EXTENDEDKEY
    } else {
        KEYBD_EVENT_FLAGS(0)
    };
    let key = |vk, scan_code, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan_code,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: OWN_INPUT,
            },
        },
    };
    let win = VK_LWIN.0;
    let inputs = [
        key(win, 0, KEYEVENTF_EXTENDEDKEY),
        key(MASK_KEY.0, 0, KEYBD_EVENT_FLAGS(0)),
        key(MASK_KEY.0, 0, KEYEVENTF_KEYUP),
        key(combo.vk, combo.scan_code, extended),
        key(combo.vk, combo.scan_code, extended | KEYEVENTF_KEYUP),
        key(win, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP),
    ];
    // SAFETY: `inputs` is a valid slice of initialized values.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize != inputs.len() {
        warn!("Windows accepted only {sent} synthetic keys");
    }

    let sent_at = Instant::now();
    while sent_at.elapsed() < ARRIVAL_TIMEOUT {
        if take_mask_hotkey() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

fn take_mask_hotkey() -> bool {
    let mut msg = MSG::default();
    let mut others = Vec::new();
    let mut found = false;
    // SAFETY: `msg` is a valid out pointer.
    while !found
        && unsafe { PeekMessageW(&mut msg, None, WM_HOTKEY, WM_HOTKEY, PM_REMOVE) }.as_bool()
    {
        found = msg.wParam.0 >= MASK_ID as usize;
        if !found {
            others.push(msg);
        }
    }
    for msg in others {
        // SAFETY: posting to the current thread has no memory preconditions.
        let _ =
            unsafe { PostThreadMessageW(GetCurrentThreadId(), WM_HOTKEY, msg.wParam, msg.lParam) };
    }
    found
}

/// Windows always locks by itself on a real Win+L, but never on a synthetic one.
pub(super) fn is_lock(combo: Combo) -> bool {
    combo.vk == u16::from(b'L')
        && combo.modifiers
            == Modifiers {
                win: true,
                ..Modifiers::NONE
            }
}

pub(super) fn lock() {
    // SAFETY: no preconditions.
    if let Err(e) = unsafe { LockWorkStation() } {
        warn!("failed to lock the computer: {e}");
    }
}

/// Does what Windows would do for the combo, without synthetic input.
pub(super) fn run_directly(combo: Combo) {
    // Opening things may take long, and the keyboard waits for the calling thread.
    let spawned = std::thread::Builder::new()
        .name("win-combo".into())
        .spawn(move || {
            if !replacement(combo) {
                warn!(
                    "Win combo with key {:#04x} not available: synthetic input is blocked",
                    combo.vk
                );
            }
        });
    if let Err(e) = spawned {
        warn!("failed to run a Win combo: {e}");
    }
}

fn replacement(combo: Combo) -> bool {
    let Modifiers {
        ctrl, alt, shift, ..
    } = combo.modifiers;
    let key = VIRTUAL_KEY(combo.vk);
    let letter = char::from(u8::try_from(combo.vk).unwrap_or_default());
    // SAFETY (both `with_shell` calls): plain calls on a valid interface.
    match (ctrl, alt, shift) {
        (false, false, false) if key == VK_UP || key == VK_DOWN => resize_focused(key == VK_UP),
        (false, false, false) if key == VK_TAB => {
            with_shell(|shell| unsafe { shell.WindowSwitcher() })
        }
        (false, false, false) => match letter {
            'E' => open("shell:MyComputerFolder"),
            'D' => with_shell(|shell| unsafe { shell.ToggleDesktop() }),
            'R' => open("shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}"),
            'S' | 'Q' => open("shell:::{2559a1f8-21d7-11d4-bdaf-00c04f60b9f0}"),
            'I' => open_uri("ms-settings:"),
            'A' => open_uri("ms-actioncenter:controlcenter/&showFooter=true"),
            'N' => open_uri("ms-actioncenter:"),
            'K' => open_uri("ms-settings-connectabledevices:devicediscovery"),
            _ => return false,
        },
        (false, false, true) if letter == 'S' => open_uri("ms-screenclip:?source=hotkey"),
        (true, false, false) if key == VK_LEFT || key == VK_RIGHT => {
            switch_to_neighbor(key == VK_RIGHT)
        }
        _ => return false,
    }
    true
}

/// Shell folders open through Explorer, as the normal user even if BGWM is elevated.
fn open(target: &str) {
    execute("explorer.exe", target);
}

/// Windows opens the app that handles the address, never elevated.
fn open_uri(uri: &str) {
    execute(uri, "");
}

fn with_shell(run: impl FnOnce(&IShellDispatch5) -> windows::core::Result<()>) {
    // SAFETY: COM is initialized for this thread, which ends right after.
    let shell = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        CoCreateInstance::<_, IShellDispatch5>(&Shell, None, CLSCTX_INPROC_SERVER)
    };
    if let Err(e) = shell.and_then(|shell| run(&shell)) {
        warn!("the Windows shell refused a command: {e}");
    }
}

fn execute(file: &str, parameters: &str) {
    debug!("opening {file} {parameters}");
    // SAFETY: all strings are null-terminated and outlive the call.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(file),
            &HSTRING::from(parameters),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
    };
    // Documented: values up to 32 are errors.
    if result.0 as usize <= 32 {
        warn!(
            "failed to open {file} {parameters}: code {}",
            result.0 as usize
        );
    }
}

fn resize_focused(up: bool) {
    // SAFETY: the window may be gone, which these calls tolerate.
    unsafe {
        let hwnd = GetForegroundWindow();
        let command = match (up, IsZoomed(hwnd).as_bool()) {
            (true, _) => SW_MAXIMIZE,
            (false, true) => SW_RESTORE,
            (false, false) => SW_MINIMIZE,
        };
        let _ = ShowWindowAsync(hwnd, command);
    }
}

fn switch_to_neighbor(next: bool) {
    let result = virtual_desktop::current_workspace_index().and_then(|current| {
        let target = if next { current + 1 } else { current - 1 };
        let exists = target >= virtual_desktop::WORKSPACE_INDEX_BASE
            && target <= virtual_desktop::workspace_count()?;
        if exists {
            virtual_desktop::switch_to_workspace(target)?;
        }
        Ok(())
    });
    if let Err(e) = result {
        warn!("failed to switch workspace: {e}");
    }
}
