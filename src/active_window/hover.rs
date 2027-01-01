//! Activates the window that the mouse enters.

use tracing::debug;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, IsWindowEnabled, VIRTUAL_KEY, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, IsHungAppWindow,
    WindowFromPoint, GA_ROOT, GUITHREADINFO, GUI_INMENUMODE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE,
};

use crate::hotkeys::is_any_dragged;
use crate::virtual_desktop;
use crate::window_tracking::{is_dialog, is_full_screen, is_main_window, window_class};

/// The mouse must be in a window for two steps, so that one it only passes over is not activated.
pub const INTERVAL_MS: u32 = 40;

pub struct Hover {
    /// Where the mouse was at the last step.
    position: POINT,
    /// It is being followed.
    is_active: bool,
    has_moved: bool,
    entered: Entered,
}

impl Hover {
    pub fn new() -> Self {
        Self {
            position: cursor().unwrap_or_default(),
            is_active: false,
            has_moved: false,
            entered: Entered::default(),
        }
    }

    /// The mouse moved. `tick` must be called until it returns false.
    pub fn moved(&mut self) {
        self.has_moved = true;
        if !self.is_active {
            self.is_active = true;
            // While the mouse was still, windows may have been moved under it. It did not enter them.
            self.entered.reset(window_at(self.position));
        }
    }

    pub fn tick(&mut self) -> bool {
        let Some(position) = cursor() else {
            return true;
        };
        self.position = position;
        let window = window_at(position);
        if is_button_down() || is_any_dragged() {
            // Something is being dragged or selected.
            self.entered.reset(window);
        } else if self.entered.step(window) {
            activate(HWND(window as *mut _));
        }
        self.is_active = std::mem::take(&mut self.has_moved) || self.entered.next.is_some();
        self.is_active
    }
}

/// Which window the mouse is in.
#[derive(Debug, Default)]
struct Entered {
    window: isize,
    /// Another one, since the last step.
    next: Option<isize>,
}

impl Entered {
    fn reset(&mut self, window: isize) {
        *self = Self { window, next: None };
    }

    /// Returns true when the mouse has entered `window`.
    fn step(&mut self, window: isize) -> bool {
        let has_entered = window != self.window && self.next == Some(window);
        if has_entered || window == self.window {
            self.reset(window);
        } else {
            self.next = Some(window);
        }
        has_entered
    }
}

fn activate(window: HWND) {
    // SAFETY: no preconditions.
    let focused = unsafe { GetForegroundWindow() };
    if window == focused
        || !(is_main_window(window) || is_dialog(window))
        || !may_lose_focus(focused)
    {
        return;
    }
    // SAFETY: no preconditions. A window behind its own dialog is disabled, and activating one that
    // does not respond would block this thread.
    if unsafe { !IsWindowEnabled(window).as_bool() || IsHungAppWindow(window).as_bool() } {
        return;
    }
    if let Err(e) = virtual_desktop::focus_window(window.0 as isize) {
        debug!("could not activate the window under the mouse: {e}");
    }
}

/// The Start menu and other pop-ups close when they lose the focus, and the mouse may be on its way
/// to them. Games in full screen minimize.
fn may_lose_focus(focused: HWND) -> bool {
    if focused.is_invalid() {
        return true;
    }
    if is_full_screen(focused) || is_menu_open() {
        return false;
    }
    is_main_window(focused)
        || is_dialog(focused)
        || matches!(
            window_class(focused).as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        )
}

fn is_menu_open() -> bool {
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a valid out pointer with its size set. 0 is the thread of the focused window.
    unsafe { GetGUIThreadInfo(0, &mut info) }.is_ok()
        && [GUI_INMENUMODE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE]
            .into_iter()
            .any(|flag| info.flags.contains(flag))
}

fn is_button_down() -> bool {
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
        .into_iter()
        // SAFETY: no preconditions. The highest bit is set while the button is down.
        .any(|VIRTUAL_KEY(key)| unsafe { GetAsyncKeyState(key.into()) } < 0)
}

fn cursor() -> Option<POINT> {
    let mut point = POINT::default();
    // SAFETY: valid out pointer. Fails on the lock screen.
    unsafe { GetCursorPos(&mut point) }.ok()?;
    Some(point)
}

fn window_at(point: POINT) -> isize {
    // SAFETY: no preconditions; a null window has a null ancestor.
    unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) }.0 as isize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_is_entered_after_two_steps() {
        let mut entered = Entered::default();
        entered.reset(1);
        assert!(!entered.step(1));
        assert!(!entered.step(2));
        assert!(entered.step(2));
        // Only once.
        assert!(!entered.step(2));
    }

    #[test]
    fn window_on_the_way_is_not_entered() {
        let mut entered = Entered::default();
        entered.reset(1);
        assert!(!entered.step(2));
        assert!(!entered.step(3));
        assert!(entered.step(3));
        assert!(!entered.step(2));
        // Back before the second step.
        assert!(!entered.step(3));
        assert!(!entered.step(2));
        assert!(entered.step(2));
    }
}
