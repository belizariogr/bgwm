use crossbeam_channel::{Receiver, Sender};
use std::thread::{self, JoinHandle};
use tracing::error;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    CHILDID_SELF, EVENT_OBJECT_DESTROY, EVENT_OBJECT_SHOW, OBJID_WINDOW, WINEVENT_OUTOFCONTEXT,
};

use super::{full_process_image_path_for_hwnd, is_main_window, process_id_for_hwnd};

#[derive(Debug, Clone)]
pub enum AppWindowEvent {
    MainWindowShown {
        hwnd: isize,
        executable: String,
    },
    /// Any window, not only main ones. `pid` is `None` when the window is already gone.
    WindowDestroyed {
        pid: Option<u32>,
        hwnd: isize,
    },
}

pub struct WindowWatcher {
    _thread: JoinHandle<()>,
    event_rx: Receiver<AppWindowEvent>,
}

impl WindowWatcher {
    pub fn start() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();

        let handle = thread::spawn(move || {
            if let Err(e) = run_winevent_thread(tx.clone()) {
                error!("WinEvent watcher failed: {e}");
            }
        });

        Self {
            _thread: handle,
            event_rx: rx,
        }
    }

    pub fn events(&self) -> &Receiver<AppWindowEvent> {
        &self.event_rx
    }
}

#[derive(thiserror::Error, Debug)]
enum WatcherError {
    #[error("failed to install WinEvent hook: {0}")]
    HookInstall(String),
}

fn run_winevent_thread(tx: Sender<AppWindowEvent>) -> Result<(), WatcherError> {
    static TX: std::sync::OnceLock<Sender<AppWindowEvent>> = std::sync::OnceLock::new();
    TX.set(tx).ok();

    unsafe extern "system" fn callback(
        _hook: HWINEVENTHOOK,
        event: u32,
        hwnd_raw: HWND,
        id_object: i32,
        id_child: i32,
        _id_thread: u32,
        _time: u32,
    ) {
        let Some(tx) = TX.get() else {
            return;
        };

        // Carets, scroll bars and other parts of a window send the same events with its handle.
        if hwnd_raw.0.is_null() || id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
            return;
        }

        let hwnd = hwnd_raw.0 as isize;

        if event == EVENT_OBJECT_DESTROY {
            let pid = process_id_for_hwnd(hwnd);
            let _ = tx.send(AppWindowEvent::WindowDestroyed { pid, hwnd });
            return;
        }

        if event != EVENT_OBJECT_SHOW || !is_main_window(hwnd_raw) {
            return;
        }

        let Some(executable) = full_process_image_path_for_hwnd(hwnd) else {
            return;
        };

        let _ = tx.send(AppWindowEvent::MainWindowShown { hwnd, executable });
    }

    let hook_show = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_SHOW,
            EVENT_OBJECT_SHOW,
            None,
            Some(callback),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if hook_show.is_invalid() {
        return Err(WatcherError::HookInstall("EVENT_OBJECT_SHOW".into()));
    }

    let hook_destroy = unsafe {
        SetWinEventHook(
            EVENT_OBJECT_DESTROY,
            EVENT_OBJECT_DESTROY,
            None,
            Some(callback),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        )
    };
    if hook_destroy.is_invalid() {
        unsafe {
            let _ = UnhookWinEvent(hook_show);
        }
        return Err(WatcherError::HookInstall("EVENT_OBJECT_DESTROY".into()));
    }

    loop {
        let mut msg = std::mem::MaybeUninit::uninit();
        let ret = unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetMessageW(msg.as_mut_ptr(), None, 0, 0)
        };
        if ret.0 <= 0 {
            break;
        }
    }

    unsafe {
        let _ = UnhookWinEvent(hook_show);
        let _ = UnhookWinEvent(hook_destroy);
    }

    Ok(())
}
