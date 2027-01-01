//! While Win is held, dragging a window from anywhere moves it, and with the right button resizes it.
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
    CallNextHookEx, GetAncestor, GetCursorPos, GetWindowLongPtrW, GetWindowRect, IsHungAppWindow,
    IsZoomed, SetWindowPos, SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx, WindowFromPoint,
    GA_ROOT, GWL_STYLE, HC_ACTION, HHOOK, MSLLHOOKSTRUCT, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SW_MAXIMIZE, SW_SHOWNOACTIVATE, WH_MOUSE_LL,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_RBUTTONDOWN, WM_RBUTTONUP, WS_THICKFRAME,
};

use super::hook::KeyboardHook;
use crate::virtual_desktop;
use crate::window_tracking::{is_dialog, is_full_screen, is_main_window, AppWindowEvent};

/// Pixels that the mouse must move first, so that a click does not move the window.
const THRESHOLD: i32 = 4;
const STEP: Duration = Duration::from_millis(8);
/// How long to wait for a program to follow the last step.
const ARRIVAL_TIMEOUT: Duration = Duration::from_millis(100);
/// Most programs have a larger minimum of their own.
const MIN_SIZE: i32 = 64;

/// The window being dragged, or 0.
static DRAGGED: AtomicIsize = AtomicIsize::new(0);
static RELEASED: AtomicBool = AtomicBool::new(false);
static CANCELED: AtomicBool = AtomicBool::new(false);
/// Directions in which the window must not be resized.
static KEEPS_WIDTH: AtomicBool = AtomicBool::new(false);
static KEEPS_HEIGHT: AtomicBool = AtomicBool::new(false);

pub(super) type OnDrag = Arc<Mutex<dyn Fn(AppWindowEvent) + Send>>;

thread_local! {
    /// The hook is called on the thread that installed it.
    static ON_DRAG: RefCell<Option<OnDrag>> = const { RefCell::new(None) };
    /// The program did not get the press, so it must not get the release either.
    static HIDES_RELEASE: Cell<Hidden> = const { Cell::new(Hidden { left: false, right: false }) };
}

/// Buttons whose release must be hidden.
#[derive(Debug, Clone, Copy, Default)]
struct Hidden {
    left: bool,
    right: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Move,
    /// Only the right and the bottom edges.
    Resize,
}

pub fn is_dragging(hwnd: isize) -> bool {
    DRAGGED.load(Ordering::Acquire) == hwnd
}

/// Windows does not count a button as held if its press was hidden.
pub fn is_any_dragged() -> bool {
    DRAGGED.load(Ordering::Acquire) != 0
}

/// For a resize that has just started. A step made before this is corrected by the next one.
pub fn keep_size(hwnd: isize, width: bool, height: bool) {
    if is_dragging(hwnd) {
        KEEPS_WIDTH.store(width, Ordering::Release);
        KEEPS_HEIGHT.store(height, Ordering::Release);
    }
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
        HIDES_RELEASE.set(Hidden::default());
    }
}

fn unhook(handle: HHOOK) {
    // SAFETY: no memory preconditions. Fails if Windows already dropped the hook: fine.
    let _ = unsafe { UnhookWindowsHookEx(handle) };
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let is_ours = match wparam.0 as u32 {
            button @ (WM_LBUTTONDOWN | WM_RBUTTONDOWN) => {
                // SAFETY: for HC_ACTION, `lparam` points to a MSLLHOOKSTRUCT valid during the call.
                let event = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
                let mut hidden = HIDES_RELEASE.get();
                let started = if button == WM_LBUTTONDOWN {
                    hidden.left = on_press(Action::Move, event.pt, event.time);
                    hidden.left
                } else {
                    hidden.right = on_press(Action::Resize, event.pt, event.time);
                    hidden.right
                };
                HIDES_RELEASE.set(hidden);
                started
            }
            button @ (WM_LBUTTONUP | WM_RBUTTONUP) => {
                RELEASED.store(true, Ordering::Release);
                let mut hidden = HIDES_RELEASE.get();
                let was_hidden = if button == WM_LBUTTONUP {
                    std::mem::take(&mut hidden.left)
                } else {
                    std::mem::take(&mut hidden.right)
                };
                HIDES_RELEASE.set(hidden);
                was_hidden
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
fn on_press(action: Action, cursor: POINT, time: u32) -> bool {
    if DRAGGED.load(Ordering::Acquire) != 0 {
        // The other button, or the release was missed.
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
    if action == Action::Resize && !is_resizable(window) {
        return false;
    }
    let Some(on_drag) = ON_DRAG.with_borrow(Clone::clone) else {
        return false;
    };
    KeyboardHook::use_win();
    let hwnd = window.0 as isize;
    RELEASED.store(false, Ordering::Release);
    CANCELED.store(false, Ordering::Release);
    KEEPS_WIDTH.store(false, Ordering::Release);
    KEEPS_HEIGHT.store(false, Ordering::Release);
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
            follow(action, hwnd, cursor, || send(AppWindowEvent::WindowDragged));
            DRAGGED.store(0, Ordering::Release);
            send(AppWindowEvent::WindowDragEnded { hwnd });
        });
    if let Err(e) = spawned {
        warn!("failed to drag a window: {e}");
        DRAGGED.store(0, Ordering::Release);
        return false;
    }
    true
}

/// Moves or resizes the window with the mouse until the button is released.
fn follow(action: Action, hwnd: isize, start: POINT, changed: impl Fn()) {
    let window = HWND(hwnd as *mut _);
    if let Err(e) = virtual_desktop::focus_window(hwnd) {
        debug!("could not activate the dragged window: {e}");
    }
    let Some(before) = rect(window) else {
        return;
    };
    // SAFETY: no preconditions.
    let was_maximized = unsafe { IsZoomed(window) }.as_bool();
    // The window as it would be with the mouse at the start, known once it moves.
    let mut origin = None;
    let mut last = before;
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
        let mut offset = (cursor.x - start.x, cursor.y - start.y);
        if action == Action::Resize {
            if KEEPS_WIDTH.load(Ordering::Acquire) {
                offset.0 = 0;
            }
            if KEEPS_HEIGHT.load(Ordering::Acquire) {
                offset.1 = 0;
            }
        }
        if origin.is_none() && offset.0.abs().max(offset.1.abs()) >= THRESHOLD {
            // SAFETY: no preconditions. The calls below would wait for it.
            if unsafe { IsHungAppWindow(window) }.as_bool() {
                return;
            }
            if was_maximized {
                // SAFETY: no preconditions.
                let _ = unsafe { ShowWindow(window, SW_SHOWNOACTIVATE) };
            }
            origin = match action {
                Action::Move if was_maximized => {
                    rect(window).map(|restored| under_cursor(before, restored, (start.x, start.y)))
                }
                // A maximized window keeps its size and only stops being maximized.
                Action::Move | Action::Resize => Some(before),
            };
        }
        if let Some(origin) = origin {
            let target = dragged(action, origin, offset);
            if target != last {
                last = target;
                place(action, window, target);
                changed();
            }
        }
        if is_last {
            wait_for(action, window, last);
            return;
        }
        std::thread::sleep(STEP);
    }

    if origin.is_some() {
        if was_maximized {
            // SAFETY: no preconditions.
            let _ = unsafe { ShowWindow(window, SW_MAXIMIZE) };
        } else {
            place(action, window, before);
        }
        wait_for(action, window, before);
    }
}

fn dragged(action: Action, origin: RECT, (x, y): (i32, i32)) -> RECT {
    match action {
        Action::Move => RECT {
            left: origin.left + x,
            top: origin.top + y,
            right: origin.right + x,
            bottom: origin.bottom + y,
        },
        Action::Resize => RECT {
            right: (origin.right + x).max(origin.left + MIN_SIZE),
            bottom: (origin.bottom + y).max(origin.top + MIN_SIZE),
            ..origin
        },
    }
}

/// Moves a window restored from `maximized`, so that the mouse keeps its relative place.
fn under_cursor(maximized: RECT, restored: RECT, (x, y): (i32, i32)) -> RECT {
    let scale = |offset: i32, from: i32, to: i32| {
        (i64::from(offset) * i64::from(to) / i64::from(from.max(1))) as i32
    };
    let (width, height) = (
        restored.right - restored.left,
        restored.bottom - restored.top,
    );
    let left = x - scale(x - maximized.left, maximized.right - maximized.left, width);
    let top = y - scale(y - maximized.top, maximized.bottom - maximized.top, height);
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

fn rect(window: HWND) -> Option<RECT> {
    let mut rect = RECT::default();
    // SAFETY: valid out pointer.
    unsafe { GetWindowRect(window, &mut rect) }.ok()?;
    Some(rect)
}

fn place(action: Action, window: HWND, target: RECT) {
    let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER;
    let flags = match action {
        Action::Move => flags | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
        // Waits for the program, as drawing each size takes long and the steps would pile up.
        Action::Resize => flags,
    };
    // SAFETY: plain call on a handle that may be gone, which it tolerates.
    let _ = unsafe {
        SetWindowPos(
            window,
            None,
            target.left,
            target.top,
            target.right - target.left,
            target.bottom - target.top,
            flags,
        )
    };
}

/// Resizing already waits, and the program may not accept the exact size.
fn wait_for(action: Action, window: HWND, target: RECT) {
    let since = Instant::now();
    while action == Action::Move
        && since.elapsed() < ARRIVAL_TIMEOUT
        && rect(window).is_some_and(|now| (now.left, now.top) != (target.left, target.top))
    {
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn is_resizable(window: HWND) -> bool {
    // SAFETY: a window that is gone has style 0.
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as u32;
    style & WS_THICKFRAME.0 != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn restored_window_stays_under_the_mouse() {
        let moved = under_cursor(
            rect(0, 0, 2000, 1000),
            rect(300, 300, 1300, 800),
            (1500, 100),
        );
        assert_eq!(moved, rect(750, 50, 1750, 550));
    }

    #[test]
    fn left_button_moves_and_right_button_resizes() {
        let window = rect(100, 100, 500, 400);
        assert_eq!(
            dragged(Action::Move, window, (-30, 20)),
            rect(70, 120, 470, 420)
        );
        assert_eq!(
            dragged(Action::Resize, window, (-30, 20)),
            rect(100, 100, 470, 420)
        );
        // Never inside out.
        assert_eq!(
            dragged(Action::Resize, window, (-900, -900)),
            rect(100, 100, 164, 164)
        );
    }
}
