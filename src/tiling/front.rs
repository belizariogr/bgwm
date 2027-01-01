//! Keeps floating windows in front of the tiled ones, also without the focus.

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HANDLE, HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetPropW, GetWindowLongPtrW, IsIconic, IsZoomed, RemovePropW,
    SetPropW, SetWindowPos, GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST, SWP_ASYNCWINDOWPOS,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_TOPMOST,
};

use crate::virtual_desktop;
use crate::window_tracking::{is_dialog, is_full_screen, is_main_window};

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
        if is_marked(focused) {
            // Windows does this later. Until then, the others would stay always on top behind it,
            // without the mark, so they wait for the next update.
            lower(focused, None);
            return;
        }
        // One that is always on top by itself is already in front.
        if !is_always_on_top(focused) {
            // Each goes right behind the focused one, so from back to front the order stays.
            for window in windows.into_iter().rev() {
                if window != focused && is_marked(window) {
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
        let is_tile = tiles.contains(&(window.0 as isize));
        if !covers_all && !is_tile {
            raise(window);
        } else if is_marked(window) || (!covers_all && is_always_on_top(window)) {
            // A tile that is always on top by itself would cover the floating windows.
            lower(window, None);
        }
    }
}

/// For a workspace without tiles, which must be the current one.
pub fn restore_current_workspace() {
    lower_all(windows_here());
}

/// On all workspaces.
pub fn restore_all() {
    lower_all(enumerate());
}

/// Each goes in front of the previous one, so from back to front the order stays.
fn lower_all(windows: Vec<HWND>) {
    for window in windows.into_iter().rev() {
        if is_marked(window) {
            lower(window, None);
        }
    }
}

/// Windows that may have to be in front, from front to back.
fn windows_here() -> Vec<HWND> {
    let mut windows = enumerate();
    // Dialogs too, or a floating window could hide the question that a tiled one is waiting for.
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

/// Floating windows that are always on top by themselves are left alone.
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
