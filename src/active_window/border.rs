//! The border itself: a window that the mouse goes through, as large as the active one.

use std::sync::OnceLock;

use tracing::debug;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND,
};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow, GetWindow,
    GetWindowLongPtrW, RegisterClassW, SetWindowPos, ShowWindow, UpdateLayeredWindow, GWL_EXSTYLE,
    GW_HWNDPREV, HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::tiling::{is_maximized, is_shown, monitor, visible_bounds, work_area, Rect};
use crate::window_tracking::{is_dialog, is_full_screen, is_main_window};

const CLASS: PCWSTR = w!("BGWM.ActiveBorder");
/// Of the windows of Windows 11, at 96 DPI.
const CORNER_RADIUS: f32 = 8.0;
/// Windows draws a line along the edge of each window. The border starts on it, or it would look like a
/// gap between the two.
const SYSTEM_LINE: i32 = 1;

/// What was drawn. Moving needs no new drawing.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shape {
    width: i32,
    height: i32,
    /// Of the corners of the window inside.
    radius: f32,
}

/// Destroyed when dropped.
pub struct Border {
    window: HWND,
    color: [u8; 3],
    thickness: i32,
    /// Windows 10 has square windows.
    has_round_corners: bool,
    /// The window whose line has our color.
    colored: Option<HWND>,
    shown: Option<(Rect, Shape)>,
}

impl Border {
    /// Must be used on a thread with a message loop.
    pub fn new(color: [u8; 3], thickness: i32) -> windows::core::Result<Self> {
        static REGISTERED: OnceLock<()> = OnceLock::new();
        // SAFETY: the class name is static, and `window_proc` has the required signature and lives
        // as long as the process. The size passed is that of `corners`.
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            REGISTERED.get_or_init(|| {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(window_proc),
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
            let corners = DWMWCP_DONOTROUND;
            // Only Windows 11 knows this setting.
            let has_round_corners = DwmSetWindowAttribute(
                window,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corners as *const windows::Win32::Graphics::Dwm::DWM_WINDOW_CORNER_PREFERENCE)
                    .cast(),
                std::mem::size_of_val(&corners) as u32,
            )
            .is_ok();
            Ok(Self {
                window,
                color,
                thickness,
                has_round_corners,
                colored: None,
                shown: None,
            })
        }
    }

    /// Goes to the window that has the focus now.
    pub fn update(&mut self) {
        // SAFETY: no preconditions.
        let active = unsafe { GetForegroundWindow() };
        let hwnd = active.0 as isize;
        let has_border = (is_main_window(active) || is_dialog(active))
            && is_shown(hwnd)
            && !is_full_screen(active);
        let bounds = has_border.then(|| visible_bounds(hwnd)).flatten();
        let Some(bounds) = bounds else {
            self.hide();
            return;
        };
        let is_maximized = is_maximized(hwnd);
        let area = work_area(monitor(hwnd)).unwrap_or(bounds);
        // Windows may say that a maximized window goes on under the taskbar.
        let edges = if is_maximized { area } else { bounds };
        let frame = around(edges, area, self.thickness - SYSTEM_LINE);
        let radius = if self.has_round_corners && !is_maximized {
            // SAFETY: returns 0 if the window is gone.
            CORNER_RADIUS * unsafe { GetDpiForWindow(active) }.max(96) as f32 / 96.0
                - SYSTEM_LINE as f32
        } else {
            0.0
        };
        let shape = Shape {
            width: frame.right - frame.left,
            height: frame.bottom - frame.top,
            radius,
        };
        if self.shown != Some((frame, shape)) {
            let is_drawn = self.shown.is_some_and(|(_, drawn)| drawn == shape);
            if let Err(e) = self.place(frame, (!is_drawn).then_some(shape)) {
                debug!("cannot draw the border: {e}");
                self.hide();
                return;
            }
            if self.shown.is_none() {
                // SAFETY: created by this thread.
                let _ = unsafe { ShowWindow(self.window, SW_SHOWNOACTIVATE) };
            }
            self.shown = Some((frame, shape));
        }
        self.stay_with(active);
        self.color_line_of(Some(active));
    }

    fn hide(&mut self) {
        self.color_line_of(None);
        if self.shown.take().is_some() {
            // SAFETY: created by this thread.
            let _ = unsafe { ShowWindow(self.window, SW_HIDE) };
        }
    }

    /// The line of Windows is in front of the border when that is behind the window. Before Windows 11
    /// its color cannot be changed.
    fn color_line_of(&mut self, active: Option<HWND>) {
        if self.colored == active || !self.has_round_corners {
            return;
        }
        if let Some(previous) = self.colored.take() {
            set_line_color(previous, COLORREF(DWMWA_COLOR_DEFAULT));
        }
        if let Some(active) = active {
            let [red, green, blue] = self.color;
            set_line_color(active, COLORREF(u32::from_be_bytes([0, blue, green, red])));
            self.colored = Some(active);
        }
    }

    /// Without a shape it only moves.
    fn place(&self, frame: Rect, shape: Option<Shape>) -> windows::core::Result<()> {
        let corner = POINT {
            x: frame.left,
            y: frame.top,
        };
        let Some(shape) = shape else {
            // SAFETY: valid pointer. Without a source Windows keeps the drawing.
            return unsafe {
                UpdateLayeredWindow(
                    self.window,
                    None,
                    Some(&corner),
                    None,
                    None,
                    None,
                    COLORREF(0),
                    None,
                    Default::default(),
                )
            };
        };
        let size = SIZE {
            cx: shape.width,
            cy: shape.height,
        };
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: shape.width,
                // Negative: the first row is the top one.
                biHeight: -shape.height,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
            ..Default::default()
        };
        // SAFETY: the bitmap has `width * height` pixels of 32 bits, starts as zeros, and is only
        // deleted after the slice was last used. All pointers outlive the calls.
        unsafe {
            let mut pixels = std::ptr::null_mut();
            let bitmap = CreateDIBSection(
                None,
                &info,
                DIB_RGB_COLORS,
                &mut pixels,
                HANDLE::default(),
                0,
            )?;
            let context = CreateCompatibleDC(None);
            let previous = SelectObject(context, bitmap);
            let length = shape.width as usize * shape.height as usize;
            draw(
                std::slice::from_raw_parts_mut(pixels.cast::<u32>(), length),
                shape,
                self.thickness,
                self.color,
            );
            let result = UpdateLayeredWindow(
                self.window,
                None,
                Some(&corner),
                Some(&size),
                context,
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(context, previous);
            let _ = DeleteDC(context);
            let _ = DeleteObject(bitmap);
            result
        }
    }

    /// Right in front of the active window, so that whatever covers it also covers its border. Or
    /// right behind it, which looks the same except where the border covers the edge of the window.
    fn stay_with(&self, active: HWND) {
        let is_on_top = is_always_on_top(active);
        // SAFETY: no preconditions; without a window in front it fails.
        let in_front = || unsafe { GetWindow(active, GW_HWNDPREV) }.unwrap_or_default();
        let is_in_place =
            || in_front() == self.window && is_always_on_top(self.window) == is_on_top;
        if is_in_place() {
            return;
        }
        let next = in_front();
        if is_on_top {
            // Not behind the next one: it may be of the shell, in a group of its own, and the border
            // would stop being always on top.
            self.restack(HWND_TOPMOST);
        } else if next.is_invalid() || next == self.window || is_always_on_top(next) {
            self.restack(HWND_NOTOPMOST);
            self.restack(HWND_TOP);
        } else {
            self.restack(next);
        }
        // Windows does not let a background program go to the top, and reports no error.
        if !is_in_place() {
            self.restack(active);
        }
    }

    fn restack(&self, after: HWND) {
        let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        // SAFETY: the window belongs to this thread.
        let _ = unsafe { SetWindowPos(self.window, after, 0, 0, 0, 0, flags) };
    }
}

impl Drop for Border {
    fn drop(&mut self) {
        self.color_line_of(None);
        // SAFETY: created by this thread.
        let _ = unsafe { DestroyWindow(self.window) };
    }
}

fn set_line_color(window: HWND, color: COLORREF) {
    // SAFETY: the size passed is that of `color`. Fails if the window is gone.
    let _ = unsafe {
        DwmSetWindowAttribute(
            window,
            DWMWA_BORDER_COLOR,
            std::ptr::from_ref(&color).cast(),
            std::mem::size_of_val(&color) as u32,
        )
    };
}

fn is_always_on_top(window: HWND) -> bool {
    // SAFETY: a window that is gone has style 0.
    let style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    style & WS_EX_TOPMOST.0 != 0
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the arguments come from Windows unchanged.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

/// The border goes outside the window. Where that would leave the screen it covers the edge of the
/// window instead, such as in a maximized one.
fn around(window: Rect, area: Rect, thickness: i32) -> Rect {
    let before = |edge: i32, limit: i32| {
        if edge >= limit {
            (edge - thickness).max(limit)
        } else {
            edge - thickness
        }
    };
    let after = |edge: i32, limit: i32| {
        if edge <= limit {
            (edge + thickness).min(limit)
        } else {
            edge + thickness
        }
    };
    Rect {
        left: before(window.left, area.left),
        top: before(window.top, area.top),
        right: after(window.right, area.right),
        bottom: after(window.bottom, area.bottom),
    }
}

/// Draws the border on transparent pixels, with smooth corners.
fn draw(pixels: &mut [u32], shape: Shape, thickness: i32, color: [u8; 3]) {
    let (width, height) = (shape.width, shape.height);
    let outer_radius = if shape.radius > 0.0 {
        shape.radius + thickness as f32
    } else {
        0.0
    };
    let corner = (outer_radius.ceil() as i32).max(thickness);
    let solid = premultiplied(color, 1.0);
    for (y, row) in (0..height).zip(pixels.chunks_exact_mut(width.max(1) as usize)) {
        let is_edge_row = y < thickness || y >= height - thickness;
        let is_corner_row = y < corner || y >= height - corner;
        for side in [0..corner.min(width), (width - corner).max(0)..width] {
            for x in side {
                row[x as usize] = if is_corner_row {
                    let inside = |inset: i32, radius: f32| {
                        coverage(
                            (x - inset, y - inset),
                            (width - 2 * inset, height - 2 * inset),
                            radius,
                        )
                    };
                    let alpha = inside(0, outer_radius) * (1.0 - inside(thickness, shape.radius));
                    premultiplied(color, alpha)
                } else if x < thickness || x >= width - thickness {
                    solid
                } else {
                    0
                };
            }
        }
        if is_edge_row && width > 2 * corner {
            row[corner as usize..(width - corner) as usize].fill(solid);
        }
    }
}

/// How much of a pixel is inside a rectangle with round corners, from 0 to 1.
fn coverage((x, y): (i32, i32), (width, height): (i32, i32), radius: f32) -> f32 {
    let from_center = |position: i32, length: i32| {
        let half = length as f32 / 2.0;
        (position as f32 + 0.5 - half).abs() - (half - radius)
    };
    let (dx, dy) = (from_center(x, width), from_center(y, height));
    let distance = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
    (0.5 - distance).clamp(0.0, 1.0)
}

/// As Windows wants it: each color already multiplied by the opacity.
fn premultiplied(color: [u8; 3], alpha: f32) -> u32 {
    let [red, green, blue] = color.map(|value| (f32::from(value) * alpha).round() as u8);
    u32::from_be_bytes([(alpha * 255.0).round() as u8, red, green, blue])
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn border_goes_outside_but_not_off_the_screen() {
        let area = rect(0, 0, 1920, 1040);
        assert_eq!(
            around(rect(100, 100, 500, 400), area, 4),
            rect(96, 96, 504, 404)
        );
        // Maximized, and a tile with a small space around it.
        assert_eq!(around(area, area, 4), area);
        assert_eq!(
            around(rect(2, 2, 958, 1038), area, 4),
            rect(0, 0, 962, 1040)
        );
        // Partly outside the screen.
        assert_eq!(
            around(rect(-50, 900, 300, 1200), area, 4),
            rect(-54, 896, 304, 1204)
        );
    }

    fn drawn(shape: Shape, thickness: i32) -> Vec<u32> {
        let mut pixels = vec![0; (shape.width * shape.height) as usize];
        draw(&mut pixels, shape, thickness, [0x11, 0x22, 0x33]);
        pixels
    }

    #[test]
    fn square_border_is_solid_and_empty_inside() {
        let shape = Shape {
            width: 20,
            height: 12,
            radius: 0.0,
        };
        for (i, pixel) in drawn(shape, 3).into_iter().enumerate() {
            let (x, y) = (i % 20, i / 20);
            let is_border = !(3..17).contains(&x) || !(3..9).contains(&y);
            assert_eq!(pixel, if is_border { 0xFF11_2233 } else { 0 }, "{x},{y}");
        }
    }

    #[test]
    fn round_border_has_empty_corners_and_is_symmetric() {
        let (width, height) = (60, 50);
        let shape = Shape {
            width,
            height,
            radius: 8.0,
        };
        let pixels = drawn(shape, 4);
        let at = |x: i32, y: i32| pixels[(y * width + x) as usize];
        assert_eq!(at(0, 0), 0);
        assert_eq!((at(30, 0), at(0, 25)), (0xFF11_2233, 0xFF11_2233));
        assert_eq!((at(30, 4), at(4, 25)), (0, 0));
        for y in 0..height {
            for x in 0..width {
                assert_eq!(at(x, y), at(width - 1 - x, y));
                assert_eq!(at(x, y), at(x, height - 1 - y));
            }
        }
    }

    #[test]
    fn tiny_window_does_not_panic() {
        for size in 1..30 {
            drawn(
                Shape {
                    width: size,
                    height: 31 - size,
                    radius: 8.0,
                },
                10,
            );
        }
    }
}
