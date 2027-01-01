//! Windows calls used by the tiler.

use windows::Win32::Foundation::{BOOL, E_ACCESSDENIED, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HDC, HMONITOR,
    MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetGUIThreadInfo, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId,
    IsHungAppWindow, IsIconic, IsWindowVisible, IsZoomed, SetWindowPos, ShowWindow, GUITHREADINFO,
    GUI_INMOVESIZE, GWL_STYLE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
    SW_SHOWNOACTIVATE, WS_THICKFRAME,
};

use super::layout::Rect;
use crate::virtual_desktop;

impl From<RECT> for Rect {
    fn from(r: RECT) -> Self {
        Self {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        }
    }
}

fn handle(hwnd: isize) -> HWND {
    HWND(hwnd as *mut _)
}

/// Dialogs of a fixed size do not fit a tile. Programs in full screen also drop this style.
pub fn is_resizable(hwnd: isize) -> bool {
    // SAFETY: a window that is gone has style 0.
    let style = unsafe { GetWindowLongPtrW(handle(hwnd), GWL_STYLE) } as u32;
    style & WS_THICKFRAME.0 != 0
}

pub fn cursor() -> Option<(i32, i32)> {
    let mut point = POINT::default();
    // SAFETY: valid out pointer.
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some((point.x, point.y))
}

pub fn is_shown(hwnd: isize) -> bool {
    // SAFETY: no preconditions.
    virtual_desktop::is_window_user_visible(handle(hwnd))
        && !unsafe { IsIconic(handle(hwnd)) }.as_bool()
}

/// Closed windows are not open, even if the program only hides them, such as in the tray.
/// Minimized ones are, and so are those that Windows hides while switching workspaces.
pub fn is_open(hwnd: isize) -> bool {
    // SAFETY: no preconditions.
    unsafe { IsWindowVisible(handle(hwnd)) }.as_bool()
}

/// In pixels, or 0 if the window is gone.
pub fn size(hwnd: isize) -> i64 {
    let mut r = RECT::default();
    // SAFETY: valid out pointer, left as it is if the call fails.
    let _ = unsafe { GetWindowRect(handle(hwnd), &mut r) };
    i64::from(r.right - r.left) * i64::from(r.bottom - r.top)
}

pub fn is_maximized(hwnd: isize) -> bool {
    // SAFETY: no preconditions.
    unsafe { IsZoomed(handle(hwnd)) }.as_bool()
}

/// The part of the monitor that is not covered by the taskbar.
pub fn work_area(monitor: isize) -> Option<Rect> {
    monitor_work_area(HMONITOR(monitor as *mut _))
}

/// Handle of the monitor with most of the window. For a minimized one, where it will be restored.
pub fn monitor(hwnd: isize) -> isize {
    // SAFETY: always returns a monitor, as asked by the flag.
    unsafe { MonitorFromWindow(handle(hwnd), MONITOR_DEFAULTTONEAREST) }.0 as isize
}

pub fn monitor_at((x, y): (i32, i32)) -> isize {
    // SAFETY: always returns a monitor, as asked by the flag.
    unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) }.0 as isize
}

/// Whether the user is still moving or resizing it.
pub fn is_being_dragged(hwnd: isize) -> bool {
    if crate::hotkeys::is_dragging(hwnd) {
        return true;
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid out pointer with its size set.
    unsafe {
        let thread = GetWindowThreadProcessId(handle(hwnd), None);
        // 0 would mean the thread of the focused window.
        thread != 0
            && GetGUIThreadInfo(thread, &mut info).is_ok()
            && info.flags.contains(GUI_INMOVESIZE)
    }
}

pub fn work_areas() -> Vec<Rect> {
    unsafe extern "system" fn add(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the vector below, which outlives the enumeration.
        let list = unsafe { &mut *(list.0 as *mut Vec<Rect>) };
        list.extend(monitor_work_area(monitor));
        BOOL(1)
    }

    let mut areas = Vec::new();
    // SAFETY: the callback only runs during the call.
    let _ = unsafe {
        EnumDisplayMonitors(
            HDC::default(),
            None,
            Some(add),
            LPARAM(&mut areas as *mut _ as isize),
        )
    };
    areas
}

fn monitor_work_area(monitor: HMONITOR) -> Option<Rect> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid out pointer with its size set.
    unsafe { GetMonitorInfoW(monitor, &mut info) }
        .as_bool()
        .then(|| info.rcWork.into())
}

/// Moves the window without activating it. Returns false if Windows does not allow it, which
/// happens with programs that run as administrator when BGWM does not. With `is_moving` it is asked
/// to move even if it is there, as it may still have to follow an earlier request.
pub fn place(hwnd: isize, target: Rect, is_moving: bool) -> bool {
    let window = handle(hwnd);
    // SAFETY: plain calls on a handle that may be gone, which they tolerate.
    unsafe {
        // The calls below wait for the window's thread.
        if IsHungAppWindow(window).as_bool() {
            return true;
        }
        if IsZoomed(window).as_bool() {
            let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        }

        let Some((outer, visible)) = bounds(window) else {
            return true;
        };
        if visible == target && !is_moving {
            return true;
        }
        let target = with_border(target, outer, visible);
        let moved = SetWindowPos(
            window,
            None,
            target.left,
            target.top,
            target.right - target.left,
            target.bottom - target.top,
            SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
        );
        !moved.is_err_and(|e| e.code() == E_ACCESSDENIED)
    }
}

/// The part of the window that is visible.
pub fn visible_bounds(hwnd: isize) -> Option<Rect> {
    bounds(handle(hwnd)).map(|(_, visible)| visible)
}

/// The window's rectangle and the part of it that is visible.
fn bounds(window: HWND) -> Option<(Rect, Rect)> {
    let (mut outer, mut visible) = (RECT::default(), RECT::default());
    // SAFETY: both are valid out pointers, and the size passed is that of `visible`.
    unsafe {
        GetWindowRect(window, &mut outer).ok()?;
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut visible as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
        .ok()?;
    }
    Some((outer.into(), visible.into()))
}

/// Windows have an invisible border for resizing with the mouse, which would leave a gap.
fn with_border(target: Rect, outer: Rect, visible: Rect) -> Rect {
    Rect {
        left: target.left + outer.left - visible.left,
        top: target.top + outer.top - visible.top,
        right: target.right + outer.right - visible.right,
        bottom: target.bottom + outer.bottom - visible.bottom,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, MSG, PM_REMOVE,
        SW_SHOWMAXIMIZED, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
    };

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn invisible_border_goes_outside_the_tile() {
        assert_eq!(
            with_border(
                rect(0, 0, 800, 600),
                rect(93, 100, 507, 407),
                rect(100, 100, 500, 400)
            ),
            rect(-7, 0, 807, 607)
        );
    }

    fn pump() {
        for _ in 0..40 {
            let mut msg = MSG::default();
            // SAFETY: `msg` is a valid out pointer.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    #[test]
    #[ignore = "shows a window for a moment"]
    fn places_a_real_window_exactly() {
        // SAFETY: a plain window of a system class, used and destroyed on this thread.
        unsafe {
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("BGWM test"),
                WS_OVERLAPPEDWINDOW,
                50,
                50,
                400,
                300,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let hwnd = window.0 as isize;
            let target = rect(100, 100, 701, 503);
            for show in [SW_SHOWNOACTIVATE, SW_SHOWMAXIMIZED] {
                let _ = ShowWindow(window, show);
                pump();
                assert!(is_resizable(hwnd) && is_shown(hwnd));
                // The second pass corrects the border measured while restoring.
                for _ in 0..2 {
                    assert!(place(hwnd, target, false));
                    pump();
                }
                assert!(!is_maximized(hwnd));
                assert_eq!(bounds(window).unwrap().1, target);
            }
            DestroyWindow(window).unwrap();
        }
    }
}
