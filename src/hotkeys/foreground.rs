//! Notices focus changes, which decide whether Windows shows us the keyboard, and logs them.
//! Window titles are not logged, as they may contain private data.

use tracing::{debug, warn};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{SetWinEventHook, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    EVENT_SYSTEM_DESKTOPSWITCH, EVENT_SYSTEM_FOREGROUND, WINEVENT_OUTOFCONTEXT,
};

use super::hook::KeyboardHook;

use crate::window_tracking::{
    is_process_elevated, process_id_for_hwnd, process_name, window_class,
};

/// Needs a message loop on the calling thread. Active until that thread ends.
pub(super) fn start() {
    for event in [EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_DESKTOPSWITCH] {
        // SAFETY: `on_event` has the required signature and lives as long as the process.
        let hook = unsafe {
            SetWinEventHook(
                event,
                event,
                None,
                Some(on_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_invalid() {
            warn!("focus changes will not be noticed");
        }
    }
}

unsafe extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if event == EVENT_SYSTEM_DESKTOPSWITCH {
        // Lock screen or UAC prompt: keys are released there without the hook seeing it.
        debug!("secure desktop shown or left");
        KeyboardHook::forget_pressed_keys();
        return;
    }
    let pid = process_id_for_hwnd(hwnd.0 as isize).unwrap_or_default();
    let elevated = is_process_elevated(pid);
    if elevated == Some(true) && is_process_elevated(std::process::id()) == Some(false) {
        // The hook sees nothing from now on.
        KeyboardHook::forget_pressed_keys();
    }
    debug!(
        "focus: {} (class {}, elevated: {})",
        process_name(pid).unwrap_or_else(|| format!("pid {pid}")),
        window_class(hwnd),
        match elevated {
            Some(true) => "yes",
            Some(false) => "no",
            None => "unknown",
        }
    );
}
