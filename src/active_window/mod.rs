//! Border around the window that has the focus, and focus that follows the mouse.
//!
//! Both only listen to events of Windows, on a thread of their own that exists while one is on. The
//! border would otherwise fall behind a moving window when the main thread is busy.

mod border;
mod hover;

use std::cell::RefCell;
use std::thread::JoinHandle;

use tracing::warn;
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetForegroundWindow, GetMessageW, KillTimer, PeekMessageW,
    PostThreadMessageW, SetTimer, CHILDID_SELF, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_HIDE,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED,
    EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, MSG,
    OBJID_CURSOR, OBJID_WINDOW, PM_NOREMOVE, WINEVENT_OUTOFCONTEXT, WM_APP, WM_QUIT, WM_TIMER,
};

use crate::config::ActiveWindowSettings;
use border::Border;
use hover::Hover;

const WM_UPDATE_BORDER: u32 = WM_APP + 1;
/// Changes of the stacking order have no event, so the border is checked a few times after the
/// last one, until the tiler and the programs are done.
const CHECK_INTERVAL_MS: u32 = 100;
const CHECKS: u32 = 4;

/// Ranges of events to listen to.
const EVENTS: [(u32, u32); 5] = [
    (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
    (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
    (EVENT_OBJECT_SHOW, EVENT_OBJECT_HIDE),
    (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE),
    (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
];

/// Active until dropped.
pub struct ActiveWindow {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl ActiveWindow {
    pub fn start(settings: ActiveWindowSettings) -> std::io::Result<Self> {
        let (ready_tx, ready_rx) = crossbeam_channel::bounded(1);
        let thread = std::thread::Builder::new()
            .name("active-window".into())
            .spawn(move || {
                let mut msg = MSG::default();
                // SAFETY: `msg` is a valid out pointer. The call creates the message queue, which
                // must exist before anyone posts to this thread.
                let thread_id = unsafe {
                    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                    GetCurrentThreadId()
                };
                let _ = ready_tx.send(thread_id);
                run(&settings, thread_id);
            })?;
        let thread_id = ready_rx.recv().map_err(std::io::Error::other)?;
        Ok(Self {
            thread_id,
            thread: Some(thread),
        })
    }
}

impl Drop for ActiveWindow {
    fn drop(&mut self) {
        // SAFETY: no preconditions; fails if the thread is already gone.
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct State {
    thread_id: u32,
    border: Option<Border>,
    hover: Option<Hover>,
    /// An update of the border was already asked for.
    update_pending: bool,
    checks_left: u32,
    check_timer: usize,
    hover_timer: usize,
}

thread_local! {
    /// The callback is called on the thread that installed the hooks.
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn run(settings: &ActiveWindowSettings, thread_id: u32) {
    let border = settings.border.then(|| {
        Border::new(settings.border_color, settings.border_width as i32)
            .inspect_err(|e| warn!("no border around the active window: {e}"))
            .ok()
    });
    STATE.set(Some(State {
        thread_id,
        border: border.flatten(),
        hover: settings.focus_follows_mouse.then(Hover::new),
        update_pending: false,
        checks_left: 0,
        check_timer: 0,
        hover_timer: 0,
    }));
    let mut hooks = Vec::new();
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
            warn!("changes of the active window will not be noticed ({first:#x})");
        } else {
            hooks.push(hook);
        }
    }
    with_state(State::ask_update);

    let mut msg = MSG::default();
    // SAFETY: `msg` is a valid out pointer. Timers without a window arrive here as messages.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        match msg.message {
            WM_UPDATE_BORDER if msg.hwnd.is_invalid() => with_state(State::update_border),
            WM_TIMER if msg.hwnd.is_invalid() => with_state(|state| state.on_timer(msg.wParam.0)),
            // SAFETY: the message comes from Windows unchanged.
            _ => unsafe {
                DispatchMessageW(&msg);
            },
        }
    }

    for hook in hooks {
        // SAFETY: installed above by this thread.
        let _ = unsafe { UnhookWinEvent(hook) };
    }
    STATE.set(None);
}

/// Windows may call the callback again during a call made by it, which is then ignored.
fn with_state(action: impl FnOnce(&mut State)) {
    STATE.with(|state| {
        if let Ok(mut state) = state.try_borrow_mut() {
            if let Some(state) = state.as_mut() {
                action(state);
            }
        }
    });
}

unsafe extern "system" fn callback(
    _hook: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    id_object: i32,
    id_child: i32,
    _id_thread: u32,
    _time: u32,
) {
    if id_object == OBJID_CURSOR.0 {
        if event == EVENT_OBJECT_LOCATIONCHANGE {
            with_state(State::on_mouse_moved);
        }
        return;
    }
    if id_object != OBJID_WINDOW.0 || id_child != CHILDID_SELF as i32 {
        return;
    }
    // SAFETY: no preconditions.
    if event == EVENT_SYSTEM_FOREGROUND || window == unsafe { GetForegroundWindow() } {
        with_state(State::ask_update);
    }
}

impl State {
    /// A moving window sends many events, and one update serves all that are waiting.
    fn ask_update(&mut self) {
        if self.border.is_none() || self.update_pending {
            return;
        }
        // SAFETY: no preconditions.
        let posted =
            unsafe { PostThreadMessageW(self.thread_id, WM_UPDATE_BORDER, WPARAM(0), LPARAM(0)) };
        self.update_pending = posted.is_ok();
    }

    fn update_border(&mut self) {
        self.update_pending = false;
        if let Some(border) = &mut self.border {
            border.update();
        }
        self.checks_left = CHECKS;
        start_timer(&mut self.check_timer, CHECK_INTERVAL_MS);
    }

    fn on_mouse_moved(&mut self) {
        if let Some(hover) = &mut self.hover {
            hover.moved();
            start_timer(&mut self.hover_timer, hover::INTERVAL_MS);
        }
    }

    fn on_timer(&mut self, id: usize) {
        if id == self.check_timer {
            if let Some(border) = &mut self.border {
                border.update();
            }
            self.checks_left = self.checks_left.saturating_sub(1);
            if self.checks_left == 0 {
                stop_timer(&mut self.check_timer);
            }
        } else if id == self.hover_timer {
            if let Some(hover) = &mut self.hover {
                if !hover.tick() {
                    stop_timer(&mut self.hover_timer);
                }
            }
        }
    }
}

/// Does nothing if it is already running.
fn start_timer(timer: &mut usize, interval_ms: u32) {
    if *timer == 0 {
        // SAFETY: without a window, Windows chooses the id. It ends with the thread.
        *timer = unsafe { SetTimer(None, 0, interval_ms, None) };
    }
}

fn stop_timer(timer: &mut usize) {
    // SAFETY: created by this thread.
    let _ = unsafe { KillTimer(None, std::mem::take(timer)) };
}
