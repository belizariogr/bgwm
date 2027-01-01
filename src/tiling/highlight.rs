//! Border that shows where a dragged window will go.

use std::sync::OnceLock;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRoundRectRgn, CreateSolidBrush, DeleteObject, FillRect, SetWindowRgn, HDC,
    RGN_DIFF,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect, RegisterClassW, SetWindowPos,
    ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_SHOWWINDOW, SW_HIDE, WM_ERASEBKGND, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::Win32::UI::WindowsAndMessaging::{SetLayeredWindowAttributes, LWA_ALPHA};

use super::layout::Rect;

const CLASS: PCWSTR = w!("BGWM.TileHighlight");
const THICKNESS: i32 = 4;
/// Diameter of the corners, close to those of Windows 11 windows.
const CORNER: i32 = 16;
const OPACITY: u8 = 230;
const DEFAULT_COLOR: COLORREF = COLORREF(0x00D4_7800);

/// Hidden when created and destroyed when dropped. The mouse goes through it.
#[derive(Debug)]
pub struct Highlight {
    window: HWND,
    shown: Option<Rect>,
}

impl Highlight {
    /// Must be used on a thread with a message loop.
    pub fn new() -> windows::core::Result<Self> {
        static REGISTERED: OnceLock<()> = OnceLock::new();
        // SAFETY: the class name is static, and `paint` has the required signature and lives as
        // long as the process.
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            REGISTERED.get_or_init(|| {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(paint),
                    hInstance: instance,
                    lpszClassName: CLASS,
                    ..Default::default()
                });
            });
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                CLASS,
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                instance,
                None,
            )?;
            let highlight = Self {
                window,
                shown: None,
            };
            SetLayeredWindowAttributes(window, COLORREF(0), OPACITY, LWA_ALPHA)?;
            Ok(highlight)
        }
    }

    /// Draws the border just inside `target`, or nothing.
    pub fn show(&mut self, target: Option<Rect>) {
        if self.shown == target {
            return;
        }
        self.shown = target;
        // SAFETY: the window belongs to this thread, and the regions are created here. Windows
        // owns `outer` after `SetWindowRgn`.
        unsafe {
            let Some(target) = target else {
                let _ = ShowWindow(self.window, SW_HIDE);
                return;
            };
            let (width, height) = (target.right - target.left, target.bottom - target.top);
            let outer = CreateRoundRectRgn(0, 0, width + 1, height + 1, CORNER, CORNER);
            let inner = CreateRoundRectRgn(
                THICKNESS,
                THICKNESS,
                width - THICKNESS + 1,
                height - THICKNESS + 1,
                CORNER - THICKNESS,
                CORNER - THICKNESS,
            );
            CombineRgn(outer, outer, inner, RGN_DIFF);
            let _ = DeleteObject(inner);
            SetWindowRgn(self.window, outer, BOOL(1));
            let _ = SetWindowPos(
                self.window,
                HWND_TOPMOST,
                target.left,
                target.top,
                width,
                height,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
    }
}

impl Drop for Highlight {
    fn drop(&mut self) {
        // SAFETY: created by this thread.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

/// The accent color of Windows.
fn accent_color() -> COLORREF {
    let (mut argb, mut opaque) = (0, BOOL(0));
    // SAFETY: both are valid out pointers.
    match unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) } {
        Ok(()) => to_colorref(argb),
        Err(_) => DEFAULT_COLOR,
    }
}

fn to_colorref(argb: u32) -> COLORREF {
    let [_, red, green, blue] = argb.to_be_bytes();
    COLORREF(u32::from_be_bytes([0, blue, green, red]))
}

unsafe extern "system" fn paint(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message != WM_ERASEBKGND {
        // SAFETY: the arguments come from Windows unchanged.
        return unsafe { DefWindowProcW(window, message, wparam, lparam) };
    }
    // SAFETY: for this message `wparam` is the device context to draw on.
    unsafe {
        let mut area = RECT::default();
        let _ = GetClientRect(window, &mut area);
        let brush = CreateSolidBrush(accent_color());
        FillRect(HDC(wparam.0 as *mut _), &area, brush);
        let _ = DeleteObject(brush);
    }
    LRESULT(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_order_is_converted() {
        assert_eq!(to_colorref(0xC400_78D4), COLORREF(0x00D4_7800));
    }
}
