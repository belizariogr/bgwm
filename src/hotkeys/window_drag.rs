//! Moves a window by dragging it from anywhere while Win is held.
//!
//! The mouse hook only sees the button. A thread follows the cursor, as moving a window may take
//! longer than a hook is allowed to. Windows has a move of its own, but it ends at once when the
//! window did not get the click, and the click must not reach the program.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tracing::{debug, warn};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetAncestor, GetCursorPos, GetWindowRect, IsHungAppWindow, IsZoomed,
    SetWindowPos, SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx, WindowFromPoint, GA_ROOT,
    HC_ACTION, HHOOK, MSLLHOOKSTRUCT, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
    SWP_NOSIZE, SWP_NOZORDER, SW_MAXIMIZE, SW_SHOWNOACTIVATE, WH_MOUSE_LL, WM_LBUTTONDOWN,
    WM_LBUTTONUP,
};

use super::hook::KeyboardHook;
use crate::virtual_desktop;
use crate::window_tracking::{is_dialog, is_full_screen, is_main_window, AppWindowEvent};

/// Pixels that the mouse must move first, so that a click does not move the window.
const THRESHOLD: i32 = 4;
const STEP: Duration = Duration::from_millis(8);
/// How long to wait for a program to follow the last step.
const ARRIVAL_TIMEOUT: Duration = Duration::from_millis(100);

/// The window being dragged, or 0.
static DRAGGED: AtomicIsize = AtomicIsize::new(0);
static RELEASED: AtomicBool = AtomicBool::new(false);
static CANCELED: AtomicBool = AtomicBool::new(false);

pub(super) type OnDrag = Arc<Mutex<dyn Fn(AppWindowEvent) + Send>>;

thread_local! {
    /// The hook is called on the thread that installed it.
    static ON_DRAG: RefCell<Option<OnDrag>> = const { RefCell::new(None) };
    /// The program did not get the press, so it must not get the release either.
    static HIDES_RELEASE: Cell<bool> = const { Cell::new(false) };
}

pub fn is_dragging(hwnd: isize) -> bool {
    DRAGGED.load(Ordering::Acquire) == hwnd
}

/// Puts the window back. Returns false if none is being dragged.
pub(super) fn cancel() -> bool {
    let is_active = DRAGGED.load(Ordering::Acquire) != 0;
    if is_active {
        CANCELED.store(true, Ordering::Release);
    }
    is_active
}

/// Installed only while the option is on. Belongs to the thread of the keyboard hook.
pub(super) struct MouseHook {
    handle: Option<HHOOK>,
}

impl MouseHook {
    pub fn install(on_drag: OnDrag) -> Self {
        ON_DRAG.set(Some(on_drag));
        let mut hook = Self { handle: None };
        hook.refresh();
        hook
    }

    /// Windows silently drops a hook that answers late, so it is installed again now and then.
    pub fn refresh(&mut self) {
        // SAFETY: `hook_proc` has the required signature and lives as long as the process.
        match unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), HINSTANCE::default(), 0) } {
            Ok(new) => {
                if let Some(old) = self.handle.replace(new) {
                    unhook(old);
                }
            }
            Err(e) => warn!("failed to install the mouse hook: {e}"),
        }
    }
}

impl Drop for MouseHook {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            unhook(handle);
        }
        RELEASED.store(true, Ordering::Release);
        HIDES_RELEASE.set(false);
    }
}

fn unhook(handle: HHOOK) {
    // SAFETY: no memory preconditions. Fails if Windows already dropped the hook: fine.
    let _ = unsafe { UnhookWindowsHookEx(handle) };
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let is_ours = match wparam.0 as u32 {
            WM_LBUTTONDOWN => {
                // SAFETY: for HC_ACTION, `lparam` points to a MSLLHOOKSTRUCT valid during the call.
                let event = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
                let started = on_press(event.pt, event.time);
                HIDES_RELEASE.set(started);
                started
            }
            WM_LBUTTONUP => {
                RELEASED.store(true, Ordering::Release);
                HIDES_RELEASE.replace(false)
            }
            _ => false,
        };
        if is_ours {
            return LRESULT(1);
        }
    }
    // SAFETY: forwards the arguments received from Windows.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Returns true if the press starts a drag.
fn on_press(cursor: POINT, time: u32) -> bool {
    if DRAGGED.load(Ordering::Acquire) != 0 {
        // Its release was missed.
        RELEASED.store(true, Ordering::Release);
        return false;
    }
    if !KeyboardHook::is_win_held(time) {
        return false;
    }
    // SAFETY: no preconditions; both return null if there is no window.
    let window = unsafe { GetAncestor(WindowFromPoint(cursor), GA_ROOT) };
    if !(is_main_window(window) || is_dialog(window)) || is_full_screen(window) {
        return false;
    }
    let Some(on_drag) = ON_DRAG.with_borrow(Clone::clone) else {
        return false;
    };
    KeyboardHook::use_win();
    let hwnd = window.0 as isize;
    RELEASED.store(false, Ordering::Release);
    CANCELED.store(false, Ordering::Release);
    DRAGGED.store(hwnd, Ordering::Release);
    let spawned = std::thread::Builder::new()
        .name("window-drag".into())
        .spawn(move || {
            let send = |event| {
                if let Ok(on_drag) = on_drag.lock() {
                    on_drag(event);
                }
            };
            send(AppWindowEvent::WindowDragStarted { hwnd });
            follow(hwnd, cursor, || send(AppWindowEvent::WindowDragged));
            DRAGGED.store(0, Ordering::Release);
            send(AppWindowEvent::WindowDragEnded { hwnd });
        });
    if let Err(e) = spawned {
        warn!("failed to move a window: {e}");
        DRAGGED.store(0, Ordering::Release);
        return false;
    }
    true
}

/// Moves the window with the mouse until the button is released.
fn follow(hwnd: isize, start: POINT, moved: impl Fn()) {
    let window = HWND(hwnd as *mut _);
    if let Err(e) = virtual_desktop::focus_window(hwnd) {
        debug!("could not activate the dragged window: {e}");
    }
    let Some(before) = rect(window) else {
        return;
    };
    // SAFETY: no preconditions.
    let was_maximized = unsafe { IsZoomed(window) }.as_bool();
    // Where the window was under the mouse, once it moves.
    let mut origin = None;
    let mut last = (before.left, before.top);
    loop {
        let is_last = RELEASED.load(Ordering::Acquire);
        if CANCELED.load(Ordering::Acquire) {
            break;
        }
        let mut cursor = POINT::default();
        // SAFETY: valid out pointer. Fails while the computer is locked.
        if unsafe { GetCursorPos(&mut cursor) }.is_err() {
            return;
        }
        let (x, y) = (cursor.x - start.x, cursor.y - start.y);
        if origin.is_none() && x.abs().max(y.abs()) >= THRESHOLD {
            // SAFETY: no preconditions. The calls below would wait for it.
            if unsafe { IsHungAppWindow(window) }.as_bool() {
                return;
            }
            origin = if was_maximized {
                // SAFETY: no preconditions.
                let _ = unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
                rect(window).map(|restored| under_cursor(before, restored, (start.x, start.y)))
            } else {
                Some((before.left, before.top))
            };
        }
        if let Some((left, top)) = origin {
            let target = (left + x, top + y);
            if target != last {
                last = target;
                place(window, target);
                moved();
            }
        }
        if is_last {
            wait_for(window, last);
            return;
        }
        std::thread::sleep(STEP);
    }

    if origin.is_some() {
        if was_maximized {
            // SAFETY: no preconditions.
            let _ = unsafe { ShowWindow(window, SW_MAXIMIZE) };
        } else {
            place(window, (before.left, before.top));
        }
        wait_for(window, (before.left, before.top));
    }
}

/// Corner for a window restored from `maximized`, so that the mouse keeps its relative place.
fn under_cursor(maximized: RECT, restored: RECT, (x, y): (i32, i32)) -> (i32, i32) {
    let scale = |offset: i32, from: i32, to: i32| {
        (i64::from(offset) * i64::from(to) / i64::from(from.max(1))) as i32
    };
    (
        x - scale(
            x - maximized.left,
            maximized.right - maximized.left,
            restored.right - restored.left,
        ),
        y - scale(
            y - maximized.top,
            maximized.bottom - maximized.top,
            restored.bottom - restored.top,
        ),
    )
}

fn rect(window: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: valid out pointer.
    unsafe { GetWindowRect(window, &mut rect) }.ok()?;
    Some(rect)
}

fn place(window: HWND, (left, top): (i32, i32)) {
    let flags = SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER;
    // SAFETY: plain call on a handle that may be gone, which it tolerates.
    let _ = unsafe { SetWindowPos(window, None, left, top, 0, 0, flags) };
}

fn wait_for(window: HWND, corner: (i32, i32)) {
    let since = Instant::now();
    while since.elapsed() < ARRIVAL_TIMEOUT
        && rect(window).is_some_and(|rect| (rect.left, rect.top) != corner)
    {
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restored_window_stays_under_the_mouse() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let corner = under_cursor(
            rect(0, 0, 2000, 1000),
            rect(300, 300, 1300, 800),
            (1500, 100),
        );
        assert_eq!(corner, (750, 50));
    }
}
