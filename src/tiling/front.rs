//! Keeps floating windows in front of the tiled ones, also without the focus.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HANDLE, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetPropW, GetWindow, GetWindowLongPtrW, IsIconic, IsZoomed,
    RemovePropW, SetPropW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, GW_OWNER, HWND_NOTOPMOST,
    HWND_TOPMOST, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_CAPTION,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

use crate::virtual_desktop;
use crate::window_tracking::{is_full_screen, is_main_window};

/// Set on the windows that BGWM made always on top. It stays if BGWM ends unexpectedly, so that the
/// next one can still undo it.
const MARK: PCWSTR = w!("BGWM.InFront");

/// For a tiled workspace, which must be the current one.
pub fn update(tiles: &[isize]) {
    // SAFETY: no preconditions.
    let focused = unsafe { GetForegroundWindow() };
    let windows = windows_here();
    // A video or a game in full screen must not be covered.
    if is_full_screen(focused) {
        let was_raised = is_marked(focused);
        if was_raised {
            lower(focused, None);
        }
        // One that is always on top by itself is already in front.
        if was_raised || !is_always_on_top(focused) {
            for window in windows.into_iter().filter(|window| *window != focused) {
                if is_marked(window) {
                    lower(window, Some(focused));
                }
            }
        }
        return;
    }
    // Each goes in front of the previous one, so the order between them stays.
    for window in windows.into_iter().rev() {
        // SAFETY: no preconditions.
        let covers_all = unsafe { IsZoomed(window) }.as_bool() || is_full_screen(window);
        if !covers_all && !tiles.contains(&(window.0 as isize)) {
            raise(window);
        } else if is_marked(window) {
            lower(window, None);
        }
    }
}

/// For a workspace without tiles, which must be the current one.
pub fn restore_current_workspace() {
    for window in windows_here() {
        if is_marked(window) {
            lower(window, None);
        }
    }
}

/// On all workspaces.
pub fn restore_all() {
    for window in enumerate() {
        if is_marked(window) {
            lower(window, None);
        }
    }
}

/// Windows that may have to be in front, from front to back.
fn windows_here() -> Vec<HWND> {
    let mut windows = enumerate();
    windows.retain(|&window| {
        let hwnd = window.0 as isize;
        // SAFETY: no preconditions.
        let is_shown = virtual_desktop::is_window_user_visible(window)
            && !unsafe { IsIconic(window) }.as_bool();
        is_shown
            && (is_main_window(window) || is_dialog(window))
            && (virtual_desktop::is_on_current_workspace(hwnd) == Some(true)
                || virtual_desktop::is_on_all_workspaces(hwnd))
    });
    windows
}

/// Windows with a title that belong to another one. Otherwise a floating window could hide the
/// question that a tiled one is waiting for.
fn is_dialog(window: HWND) -> bool {
    // SAFETY: a window that is gone has no owner and styles 0.
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_STYLE) as u32;
        GetWindow(window, GW_OWNER).is_ok_and(|owner| !owner.is_invalid())
            && style & WS_CAPTION.0 == WS_CAPTION.0
            && ex_style(window) & WS_EX_TOOLWINDOW.0 == 0
    }
}

fn ex_style(window: HWND) -> u32 {
    // SAFETY: a window that is gone has style 0.
    unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 }
}

fn is_always_on_top(window: HWND) -> bool {
    ex_style(window) & WS_EX_TOPMOST.0 != 0
}

fn is_marked(window: HWND) -> bool {
    // SAFETY: the name is static.
    !unsafe { GetPropW(window, MARK) }.is_invalid()
}

/// Windows that are always on top by themselves are left alone.
fn raise(window: HWND) {
    if is_always_on_top(window) {
        return;
    }
    // SAFETY: the name is static, and the value is never used as a handle.
    // Fails for programs that run as administrator when BGWM does not.
    if unsafe { SetPropW(window, MARK, HANDLE(std::ptr::dangling_mut())) }.is_ok() {
        restack(window, HWND_TOPMOST);
    }
}

/// In front of all normal windows, or right behind another one.
fn lower(window: HWND, behind: Option<HWND>) {
    restack(window, behind.unwrap_or(HWND_NOTOPMOST));
    // SAFETY: the name is static.
    let _ = unsafe { RemovePropW(window, MARK) };
}

fn restack(window: HWND, after: HWND) {
    // SAFETY: plain call on handles that may be gone, which it tolerates.
    let _ = unsafe {
        SetWindowPos(
            window,
            after,
            0,
            0,
            0,
            0,
            SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
        )
    };
}

fn enumerate() -> Vec<HWND> {
    unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the vector below, which outlives the enumeration.
        unsafe { &mut *(list.0 as *mut Vec<HWND>) }.push(window);
        BOOL(1)
    }
    let mut windows: Vec<HWND> = Vec::new();
    // SAFETY: `add` has the required signature and only runs during the call.
    let _ = unsafe { EnumWindows(Some(add), LPARAM(std::ptr::from_mut(&mut windows) as isize)) };
    windows
}
