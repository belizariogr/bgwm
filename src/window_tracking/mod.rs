mod watcher;

pub use watcher::{AppWindowEvent, WindowWatcher};

use std::collections::HashSet;
use std::path::Path;
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, RECT};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible,
    GWL_EXSTYLE, GWL_STYLE, GW_OWNER, WS_EX_TOOLWINDOW, WS_POPUP,
};

use crate::config::matches_executable;

const MAIN_WINDOW_MIN_WIDTH: i32 = 100;
const MAIN_WINDOW_MIN_HEIGHT: i32 = 100;

pub fn process_id_for_hwnd(hwnd: isize) -> Option<u32> {
    let hwnd = HWND(hwnd as *mut _);
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        (pid != 0).then_some(pid)
    }
}

pub fn window_class(hwnd: HWND) -> String {
    let mut buffer = [0u16; 128];
    // SAFETY: the buffer outlives the call and its length is passed along.
    let len = unsafe { windows::Win32::UI::WindowsAndMessaging::GetClassNameW(hwnd, &mut buffer) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

/// File name of the executable of a process.
pub fn process_name(pid: u32) -> Option<String> {
    let path = full_process_image_path_for_pid(pid)?;
    Some(Path::new(&path).file_name()?.to_str()?.to_owned())
}

/// `None` when Windows does not tell.
pub fn is_process_elevated(pid: u32) -> Option<bool> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Security::{
        GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::OpenProcessToken;

    // SAFETY: the out pointers are valid during the calls, and both handles are closed.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        opened.ok()?;

        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        let read = GetTokenInformation(
            token,
            TokenElevation,
            Some(std::ptr::from_mut(&mut elevation).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        read.ok()?;
        Some(elevation.TokenIsElevated != 0)
    }
}

/// As the close button does, so the program may ask to save or stay open. Windows refuses it for
/// programs that run as administrator when BGWM does not.
pub fn close_window(hwnd: isize) -> windows::core::Result<()> {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, SC_CLOSE, WM_SYSCOMMAND};

    // SAFETY: no preconditions; fails if the window is gone.
    unsafe {
        PostMessageW(
            HWND(hwnd as *mut _),
            WM_SYSCOMMAND,
            WPARAM(SC_CLOSE as usize),
            LPARAM(0),
        )
    }
}

pub fn is_window_valid(hwnd: isize) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::IsWindow;

    let hwnd = HWND(hwnd as *mut _);
    unsafe { IsWindow(hwnd).as_bool() }
}

/// Calls that wait for a window must not be made while its program is busy: they block the caller, and
/// Windows may skip the keyboard and mouse hooks meanwhile.
pub fn is_responding(hwnd: HWND) -> bool {
    use windows::Win32::Foundation::WPARAM;
    use windows::Win32::UI::WindowsAndMessaging::{SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_NULL};

    const TIMEOUT_MS: u32 = 100;
    // SAFETY: the message does nothing and carries no pointers.
    let answered = unsafe {
        SendMessageTimeoutW(
            hwnd,
            WM_NULL,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            TIMEOUT_MS,
            None,
        )
    };
    answered.0 != 0
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MainWindowInfo {
    pub hwnd: isize,
    pub pid: u32,
    /// Basename of the executable (for logging).
    pub executable: String,
    /// Full path to the executable (for rule matching).
    pub executable_path: String,
}

/// Process IDs that already had main windows when BGWM started.
/// Includes windows on other virtual desktops (not visible from the current desktop).
pub fn existing_main_window_pids() -> HashSet<u32> {
    let mut pids = HashSet::new();
    unsafe {
        let lparam = LPARAM(&mut pids as *mut _ as isize);
        let _ = EnumWindows(Some(collect_existing_main_pid), lparam);
    }
    pids
}

/// All main windows currently open, including on other virtual desktops.
pub fn enumerate_main_windows() -> Vec<MainWindowInfo> {
    let mut windows = Vec::new();
    unsafe {
        let lparam = LPARAM(&mut windows as *mut _ as isize);
        let _ = EnumWindows(Some(collect_main_windows), lparam);
    }
    windows
}

/// Running process IDs whose executable matches a configured app rule.
pub fn running_pids_for_executable(executable: &str) -> HashSet<u32> {
    let mut pids = HashSet::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return pids;
        };
        if snapshot.is_invalid() {
            return pids;
        }

        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };

        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
                let process_path = full_process_image_path_for_pid(entry.th32ProcessID)
                    .unwrap_or_else(|| name.clone());
                if matches_executable(executable, &process_path) {
                    pids.insert(entry.th32ProcessID);
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }

        let _ = CloseHandle(snapshot);
    }
    pids
}

struct EnumPidContext {
    target_pid: u32,
    found: bool,
}

struct FindExecutableWindowContext {
    executable: String,
    hwnd: Option<isize>,
}

pub fn process_has_main_window(pid: u32) -> bool {
    let mut ctx = EnumPidContext {
        target_pid: pid,
        found: false,
    };
    unsafe {
        let lparam = LPARAM(&mut ctx as *mut _ as isize);
        let _ = EnumWindows(Some(enum_process_main_window), lparam);
    }
    ctx.found
}

pub fn executable_for_hwnd(hwnd: isize) -> Option<String> {
    full_process_image_path_for_hwnd(hwnd).map(|path| normalize_exe_path(&path))
}

pub fn full_process_image_path_for_hwnd(hwnd: isize) -> Option<String> {
    let hwnd = HWND(hwnd as *mut _);
    if !is_main_window(hwnd) {
        return None;
    }

    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        full_process_image_path_for_pid(pid)
    }
}

pub fn full_process_image_path_for_pid(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut size = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(process);
        result.ok()?;

        let path = String::from_utf16_lossy(&buffer[..size as usize]);
        Some(path)
    }
}

pub fn find_main_window_for_executable(executable: &str) -> Option<isize> {
    let mut ctx = FindExecutableWindowContext {
        executable: executable.to_string(),
        hwnd: None,
    };
    unsafe {
        let lparam = LPARAM(&mut ctx as *mut _ as isize);
        let _ = EnumWindows(Some(find_executable_main_window), lparam);
    }
    ctx.hwnd
}

/// Main windows, dialogs, and those without a title bar, such as games. Not the desktop or the taskbar:
/// closing those asks to shut down the computer.
pub fn may_be_closed(hwnd: HWND) -> bool {
    /// The Start menu, search and the other panels of Windows; Task View.
    const PANELS: [&str; 2] = ["Windows.UI.Core.CoreWindow", "XamlExplorerHostIslandWindow"];

    if is_main_window(hwnd) || is_dialog(hwnd) {
        return true;
    }
    let class = window_class(hwnd);
    // SAFETY: a window that is gone is not visible and has styles 0.
    let is_normal = unsafe {
        IsWindowVisible(hwnd).as_bool()
            && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 == 0
    };
    is_normal
        && !is_shell_class(&class)
        && !PANELS.contains(&class.as_str())
        && window_rect(hwnd)
            .is_some_and(|(w, h)| w >= MAIN_WINDOW_MIN_WIDTH && h >= MAIN_WINDOW_MIN_HEIGHT)
}

/// The desktop and the taskbars.
fn is_shell_class(class: &str) -> bool {
    [
        "Shell_TrayWnd",
        "Shell_SecondaryTrayWnd",
        "Progman",
        "WorkerW",
    ]
    .contains(&class)
}

/// A window with a title that belongs to another one.
pub fn is_dialog(hwnd: HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::WS_CAPTION;

    // SAFETY: a window that is gone has no owner and styles 0.
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.is_invalid())
            && style & WS_CAPTION.0 == WS_CAPTION.0
            && ex_style & WS_EX_TOOLWINDOW.0 == 0
    }
}

/// Whether it covers a whole monitor, taskbar included. The desktop itself does not count, nor does
/// a maximized window or a tile on a monitor without a taskbar.
pub fn is_full_screen(hwnd: HWND) -> bool {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, WS_THICKFRAME};

    let mut window = RECT::default();
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: both are valid out pointers, and `info` has its size set.
    let is_known = unsafe {
        GetWindowRect(hwnd, &mut window).is_ok()
            && GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info)
                .as_bool()
    };
    // SAFETY: a window that is gone has style 0.
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    is_known
        && fills_monitor(window, info.rcMonitor, style & WS_THICKFRAME.0 != 0)
        && !matches!(window_class(hwnd).as_str(), "Progman" | "WorkerW")
}

/// Full screen ends at the edges of the monitor. A window that is only as large as the monitor has its
/// invisible resize border outside.
fn fills_monitor(window: RECT, monitor: RECT, has_resize_border: bool) -> bool {
    let border_is_outside = has_resize_border
        && window.left < monitor.left
        && window.right > monitor.right
        && window.bottom > monitor.bottom;
    !border_is_outside
        && window.left <= monitor.left
        && window.top <= monitor.top
        && window.right >= monitor.right
        && window.bottom >= monitor.bottom
}

pub fn is_main_window(hwnd: HWND) -> bool {
    is_main_window_inner(hwnd, true)
}

fn is_main_window_inner(hwnd: HWND, require_visible: bool) -> bool {
    has_main_window_style(hwnd, require_visible)
        && window_rect(hwnd)
            .is_some_and(|(w, h)| w >= MAIN_WINDOW_MIN_WIDTH && h >= MAIN_WINDOW_MIN_HEIGHT)
}

/// Minimized main windows only have the size of a small title bar.
fn is_minimized_main_window(hwnd: HWND, require_visible: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::IsIconic;

    // SAFETY: no preconditions.
    unsafe { IsIconic(hwnd) }.as_bool() && has_main_window_style(hwnd, require_visible)
}

/// All that makes a main window except its size.
fn has_main_window_style(hwnd: HWND, require_visible: bool) -> bool {
    unsafe {
        if hwnd.0.is_null() {
            return false;
        }
        if require_visible && !IsWindowVisible(hwnd).as_bool() {
            return false;
        }

        let owner = GetWindow(hwnd, GW_OWNER);
        if owner.is_ok() && !owner.unwrap().0.is_null() {
            return false;
        }

        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if (style & WS_POPUP.0) != 0 && (style & 0x00C00000) == 0 {
            // WS_POPUP without WS_CAPTION
            return false;
        }

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return false;
        }

        !is_shell_class(&window_class(hwnd))
    }
}

fn window_rect(hwnd: HWND) -> Option<(i32, i32)> {
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    unsafe {
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).ok()?;
        Some((rect.right - rect.left, rect.bottom - rect.top))
    }
}

fn normalize_exe_path(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_string()
}

unsafe extern "system" fn collect_main_windows(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let windows = &mut *(lparam.0 as *mut Vec<MainWindowInfo>);
    if !is_main_window_inner(hwnd, false) || is_own_process_window(hwnd) {
        return BOOL(1);
    }

    let hwnd_isize = hwnd.0 as isize;
    let Some(pid) = process_id_for_hwnd(hwnd_isize) else {
        return BOOL(1);
    };
    let Some(executable_path) = full_process_image_path_for_hwnd(hwnd_isize) else {
        return BOOL(1);
    };
    let executable = normalize_exe_path(&executable_path);

    windows.push(MainWindowInfo {
        hwnd: hwnd_isize,
        pid,
        executable,
        executable_path,
    });
    BOOL(1)
}

unsafe extern "system" fn collect_existing_main_pid(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let pids = &mut *(lparam.0 as *mut HashSet<u32>);
    if is_main_window_inner(hwnd, false) && !is_own_process_window(hwnd) {
        if let Some(pid) = process_id_for_hwnd(hwnd.0 as isize) {
            pids.insert(pid);
        }
    }
    BOOL(1)
}

unsafe extern "system" fn enum_process_main_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut EnumPidContext);
    if ctx.found {
        return BOOL(0);
    }

    if process_id_for_hwnd(hwnd.0 as isize) == Some(ctx.target_pid)
        && is_main_window_inner(hwnd, false)
        && !is_own_process_window(hwnd)
    {
        ctx.found = true;
        return BOOL(0);
    }

    BOOL(1)
}

unsafe extern "system" fn find_executable_main_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = &mut *(lparam.0 as *mut FindExecutableWindowContext);
    if ctx.hwnd.is_some() {
        return BOOL(0);
    }

    if !(is_main_window(hwnd) || is_minimized_main_window(hwnd, true))
        || is_own_process_window(hwnd)
    {
        return BOOL(1);
    }

    let path = process_id_for_hwnd(hwnd.0 as isize).and_then(full_process_image_path_for_pid);
    let Some(path) = path else {
        return BOOL(1);
    };
    if matches_executable(&ctx.executable, &path) {
        ctx.hwnd = Some(hwnd.0 as isize);
        return BOOL(0);
    }

    BOOL(1)
}

fn is_own_process_window(hwnd: HWND) -> bool {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        pid == GetCurrentProcessId()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_screen_has_no_border_outside_the_monitor() {
        let rect = |left, top, right, bottom| RECT {
            left,
            top,
            right,
            bottom,
        };
        let monitor = rect(0, 0, 1920, 1080);
        for border in [false, true] {
            assert!(fills_monitor(monitor, monitor, border));
            assert!(!fills_monitor(rect(0, 0, 1920, 1040), monitor, border));
        }
        // Maximized, and a tile alone, without a taskbar there.
        assert!(!fills_monitor(rect(-8, -8, 1928, 1088), monitor, true));
        assert!(!fills_monitor(rect(-7, 0, 1927, 1087), monitor, true));
    }

    #[test]
    fn minimized_main_window_is_found_by_its_style() {
        use windows::core::w;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WINDOW_EX_STYLE, WS_MINIMIZE, WS_OVERLAPPEDWINDOW,
        };

        // SAFETY: a plain window of a system class, never shown, used and destroyed on this thread.
        unsafe {
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("BGWM test"),
                WS_OVERLAPPEDWINDOW | WS_MINIMIZE,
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
            assert!(is_minimized_main_window(window, false));
            DestroyWindow(window).unwrap();
        }
    }

    #[test]
    fn normalize_exe_basename() {
        assert_eq!(
            normalize_exe_path(r"C:\Program Files\Google\Chrome\Application\chrome.exe"),
            "chrome.exe"
        );
    }

    #[test]
    fn enumerate_main_windows_does_not_panic() {
        let _ = enumerate_main_windows();
    }

    #[test]
    fn existing_main_window_pids_does_not_panic() {
        let _ = existing_main_window_pids();
    }
}
