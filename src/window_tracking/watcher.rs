use std::cell::RefCell;
use std::collections::HashSet;

use crossbeam_channel::{Receiver, Sender};
use std::thread::{self, JoinHandle};
use tracing::error;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, IsZoomed, CHILDID_SELF, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_CREATE,
    EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW,
    EVENT_OBJECT_UNCLOAKED, EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND,
    EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART, GWL_STYLE,
    OBJID_WINDOW, WINEVENT_OUTOFCONTEXT, WS_CHILD,
};

use super::{
    enumerate_main_windows, full_process_image_path_for_hwnd, is_full_screen, is_main_window,
    is_main_window_inner, process_id_for_hwnd,
};

#[derive(Debug, Clone)]
pub enum AppWindowEvent {
    /// A main window was created, or moved by its program, and is not visible yet.
    MainWindowOpening {
        hwnd: isize,
    },
    MainWindowShown {
        hwnd: isize,
        executable: String,
    },
    /// Any window, not only main ones. `pid` is `None` when the window is already gone.
    WindowDestroyed {
        pid: Option<u32>,
        hwnd: isize,
    },
    /// The user started to move or resize a top-level window with the mouse or the keyboard.
    WindowDragStarted {
        hwnd: isize,
    },
    /// That window changed. Comes for every step.
    WindowDragged,
    WindowDragEnded {
        hwnd: isize,
    },
    /// A top-level window, main or not, was hidden, minimized, maximized or restored, or its
    /// workspace was shown or left.
    WindowChanged {
        hwnd: isize,
    },
    /// Another window got the focus, or one entered or left full screen.
    FrontWindowChanged,
}

/// Ranges of events to listen to.
const EVENTS: [(u32, u32); 6] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE),
    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
    (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
];

pub struct WindowWatcher {
    _thread: JoinHandle<()>,
    event_rx: Receiver<AppWindowEvent>,
}

impl WindowWatcher {
    /// `wake` is called on the watcher thread after events that need a quick reaction.
    pub fn start(wake: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();

        let handle = thread::spawn(move || {
            if let Err(e) = run_winevent_thread(tx, Box::new(wake)) {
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

/// State of the callback, which Windows calls on the thread that installed the hooks.
struct Sink {
    tx: Sender<AppWindowEvent>,
    wake: Box<dyn Fn()>,
    maximized: HashSet<isize>,
    full_screen: HashSet<isize>,
    /// Main windows that were created and not shown yet.
    opening: HashSet<isize>,
    /// The window that the user is moving or resizing.
    dragged: Option<isize>,
}

thread_local! {
    static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
}

fn run_winevent_thread(
    tx: Sender<AppWindowEvent>,
    wake: Box<dyn Fn()>,
) -> Result<(), WatcherError> {
    // Only changes are reported, so the windows already open must be known, or the first time one of
    // them leaves full screen would go unnoticed.
    let open_windows = |test: fn(HWND) -> bool| -> HashSet<isize> {
        enumerate_main_windows()
            .into_iter()
            .map(|info| info.hwnd)
            .filter(|hwnd| test(HWND(*hwnd as *mut _)))
            .collect()
    };
    SINK.set(Some(Sink {
        tx,
        wake,
        // SAFETY: no preconditions.
        maximized: open_windows(|window| unsafe { IsZoomed(window) }.as_bool()),
        full_screen: open_windows(is_full_screen),
        opening: HashSet::new(),
        dragged: None,
    }));

    let mut hooks = Vec::new();
    let mut failed = None;
    for (first, last) in EVENTS {
        // SAFETY: `callback` has the required signature and lives as long as the process.
        let hook = unsafe {
            SetWinEventHook(
                first,
                last,
                None,
                Some(callback),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.is_invalid() {
            failed = Some(WatcherError::HookInstall(format!("{first:#x}")));
            break;
        }
        hooks.push(hook);
    }

    while failed.is_none() {
        let mut msg = std::mem::MaybeUninit::uninit();
        // SAFETY: `msg` is a valid out pointer. The callback is called inside GetMessageW.
        let ret = unsafe {
            windows::Win32::UI::WindowsAndMessaging::GetMessageW(msg.as_mut_ptr(), None, 0, 0)
        };
        if ret.0 <= 0 {
            break;
        }
    }

    for hook in hooks {
        // SAFETY: installed above by this thread.
        unsafe {
            let _ = UnhookWinEvent(hook);
        }
    }
    failed.map_or(Ok(()), Err)
}

unsafe extern "system" fn callback(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_thread: u32,
    _time: u32,
) {
    // Carets, scroll bars and other parts of a window send the same events with its handle.
    if hwnd.0.is_null() || id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
        return;
    }
    SINK.with(|sink| {
        // Windows may call this again during a call made below. A panic here would end BGWM.
        if let Ok(mut sink) = sink.try_borrow_mut() {
            if let Some(sink) = sink.as_mut() {
                sink.handle(event, hwnd);
            }
        }
    });
}

impl Sink {
    fn handle(&mut self, event: u32, window: HWND) {
        let hwnd = window.0 as isize;
        match event {
            // Too frequent to wake the main thread: a shown window is hidden first.
            EVENT_OBJECT_DESTROY => {
                self.maximized.remove(&hwnd);
                self.full_screen.remove(&hwnd);
                self.opening.remove(&hwnd);
                let pid = process_id_for_hwnd(hwnd);
                let _ = self.tx.send(AppWindowEvent::WindowDestroyed { pid, hwnd });
            }
            EVENT_OBJECT_CREATE => {
                if is_top_level(window) && is_main_window_inner(window, false) {
                    self.opening.insert(hwnd);
                    self.send(AppWindowEvent::MainWindowOpening { hwnd });
                }
            }
            EVENT_OBJECT_SHOW => {
                self.opening.remove(&hwnd);
                if !is_main_window(window) {
                    return;
                }
                if let Some(executable) = full_process_image_path_for_hwnd(hwnd) {
                    self.send(AppWindowEvent::MainWindowShown { hwnd, executable });
                }
            }
            EVENT_SYSTEM_FOREGROUND => self.send(AppWindowEvent::FrontWindowChanged),
            // Comes for every step of a movement. Only these changes have no event of its own.
            EVENT_OBJECT_LOCATIONCHANGE => {
                if self.opening.contains(&hwnd) {
                    self.send(AppWindowEvent::MainWindowOpening { hwnd });
                    return;
                }
                // SAFETY: no preconditions.
                let maximized = unsafe { IsZoomed(window) }.as_bool();
                let changed = if maximized {
                    self.maximized.insert(hwnd)
                } else {
                    self.maximized.remove(&hwnd)
                };
                if changed && is_top_level(window) {
                    self.send(AppWindowEvent::WindowChanged { hwnd });
                }
                if is_top_level(window) {
                    let changed = if is_full_screen(window) {
                        self.full_screen.insert(hwnd)
                    } else {
                        self.full_screen.remove(&hwnd)
                    };
                    if changed {
                        self.send(AppWindowEvent::FrontWindowChanged);
                    }
                }
                if self.dragged == Some(hwnd) {
                    self.send(AppWindowEvent::WindowDragged);
                }
            }
            EVENT_SYSTEM_MOVESIZESTART => {
                if is_top_level(window) {
                    self.dragged = Some(hwnd);
                    self.send(AppWindowEvent::WindowDragStarted { hwnd });
                }
            }
            EVENT_SYSTEM_MOVESIZEEND => {
                if self.dragged.take_if(|dragged| *dragged == hwnd).is_some() {
                    self.send(AppWindowEvent::WindowDragEnded { hwnd });
                }
            }
            _ => {
                if is_top_level(window) {
                    self.send(AppWindowEvent::WindowChanged { hwnd });
                }
            }
        }
    }

    fn send(&self, event: AppWindowEvent) {
        let _ = self.tx.send(event);
        (self.wake)();
    }
}

fn is_top_level(window: HWND) -> bool {
    // SAFETY: a window that is gone has style 0.
    let style = unsafe { GetWindowLongPtrW(window, GWL_STYLE) } as u32;
    style & WS_CHILD.0 == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use windows::core::w;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, ShowWindow, MSG, PM_REMOVE,
        SHOW_WINDOW_CMD, SW_HIDE, SW_SHOWMAXIMIZED, SW_SHOWMINNOACTIVE, SW_SHOWNOACTIVATE,
        WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW,
    };

    #[test]
    #[ignore = "shows a window for a moment"]
    fn reports_a_real_window() {
        let wakes = Arc::new(AtomicU32::new(0));
        let counter = Arc::clone(&wakes);
        let watcher = WindowWatcher::start(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        std::thread::sleep(Duration::from_millis(200));

        // SAFETY: a plain window of a system class, used and destroyed on this thread.
        let window = unsafe {
            CreateWindowExW(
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
        }
        .unwrap();
        let ours = window.0 as isize;
        let events = || {
            for _ in 0..40 {
                let mut msg = MSG::default();
                // SAFETY: `msg` is a valid out pointer.
                unsafe {
                    while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            watcher.events().try_iter().collect::<Vec<_>>()
        };
        let changed = |events: Vec<AppWindowEvent>| {
            events
                .iter()
                .any(|e| matches!(e, AppWindowEvent::WindowChanged { hwnd } if *hwnd == ours))
        };
        let show = |command: SHOW_WINDOW_CMD| {
            // SAFETY: the window belongs to this thread.
            let _ = unsafe { ShowWindow(window, command) };
        };

        assert!(events()
            .iter()
            .any(|e| matches!(e, AppWindowEvent::MainWindowOpening { hwnd } if *hwnd == ours)));
        show(SW_SHOWNOACTIVATE);
        assert!(events()
            .iter()
            .any(|e| matches!(e, AppWindowEvent::MainWindowShown { hwnd, .. } if *hwnd == ours)));
        assert!(wakes.load(Ordering::Relaxed) > 0);
        for command in [
            SW_SHOWMAXIMIZED,
            SW_SHOWNOACTIVATE,
            SW_SHOWMINNOACTIVE,
            SW_SHOWNOACTIVATE,
            SW_HIDE,
        ] {
            show(command);
            assert!(changed(events()), "{command:?} not reported");
        }
        // SAFETY: created above by this thread.
        unsafe { DestroyWindow(window) }.unwrap();
        assert!(events()
            .iter()
            .any(|e| matches!(e, AppWindowEvent::WindowDestroyed { hwnd, .. } if *hwnd == ours)));
    }
}
