use std::time::Duration;

use tracing::debug;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentProcessId, GetCurrentThreadId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, BringWindowToTop, EnumWindows, FindWindowW, GetForegroundWindow,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible, SetForegroundWindow, ShowWindow,
    ShowWindowAsync, ASFW_ANY, SW_RESTORE,
};

use crate::window_tracking::{is_main_window, is_responding};

const DESKTOP_FOCUS_DELAY: Duration = Duration::from_millis(50);
/// A window may stay hidden for a moment after the switch to its workspace.
const PREFERRED_FOCUS_ATTEMPTS: u32 = 6;

pub fn allow_foreground_from_background() {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

/// Windows usually activates the last used window by itself. When it does not, this activates
/// the first one in the stacking order, which is the last used. `preferred` comes before both.
pub fn restore_focus_after_desktop_change(preferred: Option<isize>) {
    let expected_workspace = match super::current_workspace_index() {
        Ok(idx) => idx,
        Err(_) => return,
    };

    std::thread::spawn(move || {
        let attempts = if preferred.is_some() {
            PREFERRED_FOCUS_ATTEMPTS
        } else {
            1
        };
        for _ in 0..attempts {
            std::thread::sleep(DESKTOP_FOCUS_DELAY);

            if super::current_workspace_index().ok() != Some(expected_workspace) {
                return;
            }
            if preferred.is_some_and(focus_window_hwnd) {
                return;
            }
        }

        if is_last_used_window_active() {
            return;
        }
        if let Some(hwnd) = topmost_window_on_current_desktop() {
            activate_window(hwnd);
        }
    });
}

pub fn focus_window_by_title(title: &str) -> bool {
    unsafe {
        let title_w: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
        let Ok(hwnd) = FindWindowW(None, PCWSTR(title_w.as_ptr())) else {
            return false;
        };
        if hwnd.0.is_null() {
            return false;
        }
        activate_window(hwnd)
    }
}

pub fn focus_window_hwnd(hwnd: isize) -> bool {
    activate_window(HWND(hwnd as *mut _))
}

/// Checked first because an always-on-top window comes before the last used one.
fn is_last_used_window_active() -> bool {
    // SAFETY: no preconditions; the handle may be null, which `is_focus_candidate` rejects.
    let foreground = unsafe { GetForegroundWindow() };
    is_focus_candidate(foreground)
        && winvd::is_window_on_current_desktop(foreground).unwrap_or(false)
}

fn topmost_window_on_current_desktop() -> Option<HWND> {
    let mut found = None;
    unsafe {
        let lparam = LPARAM(&mut found as *mut _ as isize);
        let _ = EnumWindows(Some(enum_top_window), lparam);
    }
    found
}

unsafe extern "system" fn enum_top_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let found = &mut *(lparam.0 as *mut Option<HWND>);
    if !is_focus_candidate(hwnd) {
        return BOOL(1);
    }

    match winvd::is_window_on_current_desktop(hwnd) {
        Ok(true) => {
            *found = Some(hwnd);
            BOOL(0)
        }
        _ => BOOL(1),
    }
}

fn is_focus_candidate(hwnd: HWND) -> bool {
    if !is_window_user_visible(hwnd) {
        return false;
    }

    if is_own_process_window(hwnd) {
        return false;
    }

    is_main_window(hwnd)
}

/// Returns true when the window is on-screen and not hidden by DWM cloaking.
/// Suspended UWP apps (e.g. Windows Settings with no UI open) keep a top-level
/// HWND that still reports `IsWindowVisible == true` while cloaked.
pub fn is_window_user_visible(hwnd: HWND) -> bool {
    unsafe {
        if hwnd.0.is_null() || !IsWindow(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }

        let mut cloaked: u32 = 0;
        let result = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            std::mem::size_of::<u32>() as u32,
        );
        !(result.is_ok() && cloaked != 0)
    }
}

fn activate_window(hwnd: HWND) -> bool {
    unsafe {
        if !is_window_user_visible(hwnd) {
            return false;
        }

        let target_responds = is_responding(hwnd);
        if IsIconic(hwnd).as_bool() {
            let _ = if target_responds {
                ShowWindow(hwnd, SW_RESTORE)
            } else {
                ShowWindowAsync(hwnd, SW_RESTORE)
            };
        }

        let foreground = GetForegroundWindow();
        let foreground_thread = GetWindowThreadProcessId(foreground, None);
        let target_thread = GetWindowThreadProcessId(hwnd, None);
        let current_thread = GetCurrentThreadId();

        // Sharing the input with a busy program would wait for it. One of the two is enough to be
        // allowed to change the active window.
        let foreground_responds = is_responding(foreground);
        let threads = [
            (current_thread, target_thread, target_responds),
            (
                foreground_thread,
                target_thread,
                target_responds && foreground_responds,
            ),
            (
                current_thread,
                foreground_thread,
                !target_responds && foreground_responds,
            ),
        ];
        let attach = |on: bool| {
            for (from, to, _) in threads.iter().filter(|(.., responds)| *responds) {
                let _ = AttachThreadInput(*from, *to, on);
            }
        };
        attach(true);
        let _ = AllowSetForegroundWindow(ASFW_ANY);

        let accepted = SetForegroundWindow(hwnd).as_bool();
        if target_responds {
            let _ = BringWindowToTop(hwnd);
        }
        // Windows refuses the request while it is already activating the same window.
        let focused = accepted || GetForegroundWindow() == hwnd;

        attach(false);

        if focused {
            debug!("focused hwnd {:?}", hwnd);
        }
        focused
    }
}

fn is_own_process_window(hwnd: HWND) -> bool {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}
