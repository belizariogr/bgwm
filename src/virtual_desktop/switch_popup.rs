//! Keeps the pop-up with the workspace name ("Desktop 2") from appearing on a switch.
//!
//! Windows 11 has no setting for it, so the small library in `explorer_hook` is loaded into
//! Explorer, where it stops only that pop-up. Windows removes it when BGWM exits or crashes.

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use tracing::{info, warn};
use windows::core::{s, w, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, FreeLibrary, HANDLE, HMODULE, LPARAM, LRESULT, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{
    CreateEventW, GetExitCodeProcess, OpenProcess, SetEvent, WaitForMultipleObjects, INFINITE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetShellWindow, GetWindowThreadProcessId, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, HHOOK, HOOKPROC, WH_GETMESSAGE, WM_NULL,
};

const LIBRARY: &str = "bgwm_explorer_hook.dll";
/// How often to look for Explorer while it is not ready.
const SHELL_RETRY_MS: u32 = 1000;
/// The library tries again on messages after this long, if the shell was not ready.
const WAKE_INTERVAL_MS: u32 = 1100;
const WAKES: u32 = 30;

/// Stops the pop-up until dropped, also after Explorer restarts.
pub struct SwitchPopupBlocker {
    stop: Arc<Event>,
    crashed: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl SwitchPopupBlocker {
    pub fn start() -> Result<Self, String> {
        let library = Library::load()?;
        let stop = Arc::new(Event::new()?);
        let crashed = Arc::new(AtomicBool::new(false));
        let thread = {
            let (stop, crashed) = (Arc::clone(&stop), Arc::clone(&crashed));
            std::thread::spawn(move || {
                if run(&library, &stop) == End::ExplorerCrashed {
                    crashed.store(true, Ordering::Relaxed);
                }
            })
        };
        Ok(Self {
            stop,
            crashed,
            thread: Some(thread),
        })
    }

    /// Explorer crashed with the library loaded, so it must not be used again.
    pub fn explorer_crashed(&self) -> bool {
        self.crashed.load(Ordering::Relaxed)
    }
}

impl Drop for SwitchPopupBlocker {
    fn drop(&mut self) {
        self.stop.set();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Whether the library was installed with BGWM.
pub fn is_available() -> bool {
    library_path().is_some_and(|path| path.is_file())
}

fn library_path() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.join(LIBRARY))
}

#[derive(Debug, PartialEq, Eq)]
enum End {
    Stopped,
    ExplorerClosed,
    ExplorerCrashed,
}

fn run(library: &Library, stop: &Event) -> End {
    loop {
        let end = match Shell::find() {
            Some(shell) => shell.block_popup(library, stop),
            None => None,
        };
        match end {
            Some(End::ExplorerClosed) => {}
            Some(end) => return end,
            None => {
                if wait(&[stop.0], SHELL_RETRY_MS) == Some(0) {
                    return End::Stopped;
                }
            }
        }
    }
}

/// Index of the handle that ended the wait, or `None` after the timeout.
fn wait(handles: &[HANDLE], timeout_ms: u32) -> Option<u32> {
    // SAFETY: callers keep the handles open.
    let result = unsafe { WaitForMultipleObjects(handles, false, timeout_ms) };
    (result != WAIT_TIMEOUT).then_some(result.0)
}

struct Event(HANDLE);

// SAFETY: event handles can be used from any thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    fn new() -> Result<Self, String> {
        // SAFETY: no name or security attributes.
        unsafe { CreateEventW(None, true, false, None) }
            .map(Self)
            .map_err(|e| e.to_string())
    }

    fn set(&self) {
        // SAFETY: the handle is open while `self` lives.
        let _ = unsafe { SetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: created by `new`.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Library {
    module: HMODULE,
    procedure: HOOKPROC,
}

// SAFETY: module handles can be used from any thread.
unsafe impl Send for Library {}

impl Library {
    fn load() -> Result<Self, String> {
        type Procedure = unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT;

        let path = library_path().ok_or("unknown program folder")?;
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: full path, null-terminated.
        let module = unsafe { LoadLibraryW(PCWSTR(wide.as_ptr())) }
            .map_err(|e| format!("failed to load {}: {e}", path.display()))?;
        let mut library = Self {
            module,
            procedure: None,
        };
        // SAFETY: the library exports this function with the signature of a hook procedure.
        unsafe {
            let procedure = GetProcAddress(module, s!("bgwm_message_hook"))
                .ok_or_else(|| format!("{LIBRARY} is not from this version"))?;
            library.procedure = Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                Procedure,
            >(procedure));
        }
        Ok(library)
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: loaded by `load`; no hook uses it anymore.
        let _ = unsafe { FreeLibrary(self.module) };
    }
}

/// The running Explorer and its thread that owns the workspaces.
struct Shell {
    process: HANDLE,
    thread: u32,
}

impl Shell {
    fn find() -> Option<Self> {
        // SAFETY: plain queries; the handle is closed on drop.
        unsafe {
            let mut shell_pid = 0;
            GetWindowThreadProcessId(GetShellWindow(), Some(&mut shell_pid));
            let window = FindWindowExW(
                None,
                None,
                w!("ApplicationManager_ImmersiveShellWindow"),
                None,
            )
            .ok()?;
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(window, Some(&mut pid));
            if pid == 0 || pid != shell_pid {
                return None;
            }
            let access = PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
            let process = OpenProcess(access, false, pid).ok()?;
            Some(Self { process, thread })
        }
    }

    /// Keeps the library in Explorer. Returns `None` if Explorer could not be reached.
    fn block_popup(&self, library: &Library, stop: &Event) -> Option<End> {
        let _hook = self.hook(library)?;
        info!("stopping the workspace pop-up of Explorer");
        let mut wakes = WAKES;
        loop {
            // Windows loads the library when the thread handles a message.
            let timeout = if wakes > 0 {
                wakes -= 1;
                self.wake();
                WAKE_INTERVAL_MS
            } else {
                INFINITE
            };
            match wait(&[stop.0, self.process], timeout) {
                Some(0) => return Some(End::Stopped),
                Some(_) if is_crash(self.exit_code()) => return Some(End::ExplorerCrashed),
                Some(_) => return Some(End::ExplorerClosed),
                None => {}
            }
        }
    }

    fn hook(&self, library: &Library) -> Option<Hook<'_>> {
        // SAFETY: the procedure lives in `module`, which Windows loads into the other process.
        let hook = unsafe {
            SetWindowsHookExW(
                WH_GETMESSAGE,
                library.procedure,
                library.module,
                self.thread,
            )
        };
        match hook {
            Ok(hook) => Some(Hook { hook, shell: self }),
            Err(e) => {
                warn!("failed to reach Explorer; the workspace pop-up will appear: {e}");
                None
            }
        }
    }

    fn wake(&self) {
        // SAFETY: posting to a thread that ended only fails.
        let _ = unsafe { PostThreadMessageW(self.thread, WM_NULL, WPARAM(0), LPARAM(0)) };
    }

    fn exit_code(&self) -> u32 {
        let mut code = 0;
        // SAFETY: the handle is open while `self` lives.
        let _ = unsafe { GetExitCodeProcess(self.process, &mut code) };
        code
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        // SAFETY: opened by `find`.
        let _ = unsafe { CloseHandle(self.process) };
    }
}

/// Processes killed by an unhandled exception exit with its code, such as `0xC0000005`.
fn is_crash(exit_code: u32) -> bool {
    exit_code >= 0xC000_0000
}

struct Hook<'a> {
    hook: HHOOK,
    shell: &'a Shell,
}

impl Drop for Hook<'_> {
    fn drop(&mut self) {
        // SAFETY: installed by `Shell::hook`. Fails harmlessly if Explorer already ended.
        let _ = unsafe { UnhookWindowsHookEx(self.hook) };
        // Explorer unloads the library when it handles the next message.
        self.shell.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_crash_from_a_normal_exit() {
        assert!(is_crash(0xC000_0005));
        assert!(is_crash(0xC000_0409));
        assert!(!is_crash(0));
        // Ended by Task Manager or by a restart from it.
        assert!(!is_crash(1));
    }
}
