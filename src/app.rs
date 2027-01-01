use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tracing::{debug, error, info, warn};
use tray_icon::menu::MenuEvent;
use tray_icon::TrayIconEvent;
use windows::Win32::Foundation::HWND;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent as WinitWindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::WindowId;
use winvd::DesktopEvent;

use crate::active_window::ActiveWindow;
use crate::config::{self, matches_executable, ActiveWindowSettings, Config, WorkspaceLayout};
use crate::hotkeys::{HotkeyAction, HotkeyBindings, HotkeyEngine, HotkeyEvent, WindowCommand};
use crate::process_job::ChildProcessJob;
use crate::settings;
use crate::tiling::{self, Tiler};
use crate::tray::{
    is_add_workspace_menu, is_exit_menu, is_remove_workspace_menu, is_settings_menu,
    menu_workspace_from_id, TrayController,
};
use crate::virtual_desktop::switch_popup::SwitchPopupBlocker;
use crate::virtual_desktop::{self, WORKSPACE_INDEX_BASE};
use crate::window_tracking::{
    close_window, enumerate_main_windows, existing_main_window_pids,
    find_main_window_for_executable, full_process_image_path_for_pid, is_main_window,
    is_process_elevated, is_window_valid, may_be_closed, process_has_main_window,
    process_id_for_hwnd, AppWindowEvent, WindowWatcher,
};

const ROUTE_RETRY_DELAYS: [Duration; 5] = [
    Duration::ZERO,
    Duration::from_millis(50),
    Duration::from_millis(100),
    Duration::from_millis(200),
    Duration::from_millis(200),
];
const TRAY_RETRY_INTERVAL: Duration = Duration::from_secs(1);
/// How often the workspaces are read again after BGWM starts.
const WORKSPACES_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// How long they are still read after the first answer, as Explorer may be loading them.
const WORKSPACES_SETTLE_TIME: Duration = Duration::from_secs(30);
/// How long a switch is protected from being undone by Windows (see `keep_last_switch`).
const SWITCH_GUARD: Duration = Duration::from_millis(400);
/// How long the first window of a program opened by hotkey may take to appear and still be focused.
const LAUNCH_FOCUS_TIMEOUT: Duration = Duration::from_secs(10);
const BACKGROUND_POLL_INTERVAL: Duration = Duration::from_millis(200);
/// Opening a window or switching sends many events, and the layout waits for the last one.
const TILING_DELAY: Duration = Duration::from_millis(30);
/// Slow programs fall behind the mouse if they are asked for a new size at every event.
const DRAG_STEP: Duration = Duration::from_millis(15);
/// The layout is checked again after this long, as programs may move their window after showing it.
const TILING_CHECK_DELAY: Duration = Duration::from_millis(250);

#[derive(Debug)]
struct PendingAppRoute {
    hwnd: isize,
    pid: u32,
    workspace: u32,
    executable: String,
    attempt: usize,
    due: Instant,
    /// When true, switch to the target workspace after a successful move.
    switch_on_success: bool,
}

#[derive(Debug, Clone, Copy)]
struct HotkeySwitch {
    from: u32,
    to: u32,
    at: Instant,
    /// Window to activate on arrival, instead of the last used one.
    focus: Option<isize>,
}

#[derive(Debug)]
struct PendingLaunchFocus {
    executable: String,
    until: Instant,
}

#[derive(Debug)]
pub enum UserEvent {
    Tray(TrayIconEvent),
    Menu(MenuEvent),
    Desktop(DesktopEvent),
    Hotkey(HotkeyAction),
    /// The window watcher has events to read.
    WindowsChanged,
    /// A window is being dragged with the Win key.
    WindowDrag(AppWindowEvent),
    /// An update was downloaded; exit so the installer can replace the binary.
    QuitForUpdate,
}

#[derive(Debug)]
enum PendingTrayAction {
    AddWorkspace,
    RemoveWorkspace,
}

pub struct BgwmApp {
    config: Arc<Mutex<Config>>,
    hand_over_to_admin: bool,
    proxy: Option<EventLoopProxy<UserEvent>>,
    last_config_mtime: Option<SystemTime>,
    tray: Option<TrayController>,
    hotkeys: Option<HotkeyEngine>,
    /// What the hotkey engine was last told. Window hotkeys are only for tiled workspaces.
    window_hotkeys_on: bool,
    _desktop_listener: Option<winvd::DesktopEventThread>,
    window_watcher: Option<WindowWatcher>,
    /// Processes whose first main window was already routed by app rules.
    routed_processes: HashSet<u32>,
    /// Main window handle routed for each process (for cleanup on destroy).
    routed_main_hwnd: HashMap<u32, isize>,
    /// Processes that already had main windows when BGWM started.
    pre_existing_pids: HashSet<u32>,
    pending_app_routes: Vec<PendingAppRoute>,
    current_workspace: u32,
    workspace_count: u32,
    /// When to read the workspaces again. `None` once Explorer had time to load them.
    workspaces_check_at: Option<Instant>,
    /// When Windows first told the number of workspaces.
    workspaces_known_at: Option<Instant>,
    child_job: Option<ChildProcessJob>,
    settings_child: Option<std::process::Child>,
    pending_tray_action: Option<PendingTrayAction>,
    pending_tray_menu_rebuild: bool,
    last_light_theme: Option<bool>,
    /// Set when the last icon update failed because the shell was not ready.
    tray_retry_at: Option<Instant>,
    last_switch: Option<HotkeySwitch>,
    pending_launch_focus: Option<PendingLaunchFocus>,
    popup_blocker: Option<SwitchPopupBlocker>,
    /// With the settings it was started with. `None` while both features are off.
    active_window: Option<(ActiveWindowSettings, ActiveWindow)>,
    tiler: Tiler,
    tiling_due: Option<Instant>,
    /// When the neighbors of a window that is being resized follow it.
    drag_due: Option<Instant>,
    tiling_check_pending: bool,
}

impl BgwmApp {
    pub fn new(config: Config) -> Self {
        Self {
            config: Arc::new(Mutex::new(config)),
            hand_over_to_admin: false,
            proxy: None,
            last_config_mtime: None,
            tray: None,
            hotkeys: None,
            window_hotkeys_on: true,
            _desktop_listener: None,
            window_watcher: None,
            routed_processes: HashSet::new(),
            routed_main_hwnd: HashMap::new(),
            pre_existing_pids: HashSet::new(),
            pending_app_routes: Vec::new(),
            current_workspace: WORKSPACE_INDEX_BASE,
            workspace_count: WORKSPACE_INDEX_BASE,
            workspaces_check_at: None,
            workspaces_known_at: None,
            child_job: None,
            settings_child: None,
            pending_tray_action: None,
            pending_tray_menu_rebuild: false,
            last_light_theme: None,
            tray_retry_at: None,
            last_switch: None,
            pending_launch_focus: None,
            popup_blocker: None,
            active_window: None,
            tiler: Tiler::default(),
            tiling_due: None,
            drag_due: None,
            tiling_check_pending: false,
        }
    }

    /// Resolves the configured Font Awesome glyph for a workspace, if any.
    fn icon_for_workspace(&self, workspace: u32) -> Option<crate::font_icons::IconRef> {
        let config = self.config.lock().expect("config poisoned");
        config
            .workspace_icon(workspace)
            .and_then(crate::font_icons::resolve)
    }

    /// Shows the current workspace in the tray. While the shell is starting this fails,
    /// so it is retried from the background poll.
    fn refresh_tray_icon(&mut self) {
        let icon = self.icon_for_workspace(self.current_workspace);
        let result = match &self.tray {
            Some(tray) => tray
                .set_workspace(self.current_workspace, self.workspace_count, icon)
                .map_err(|e| e.to_string()),
            None => TrayController::new(self.workspace_count, self.current_workspace, icon)
                .map(|tray| self.tray = Some(tray))
                .map_err(|e| e.to_string()),
        };

        self.tray_retry_at = match result {
            Ok(()) => None,
            Err(e) => {
                // Report only the first failure of a series.
                if self.tray_retry_at.is_none() {
                    warn!("tray icon update failed, will retry: {e}");
                }
                Some(Instant::now() + TRAY_RETRY_INTERVAL)
            }
        };
    }

    pub fn prepare(&mut self, proxy: EventLoopProxy<UserEvent>) {
        self.proxy = Some(proxy);
    }

    fn init_services(&mut self) {
        if self.refresh_workspace_state() {
            self.workspaces_known_at = Some(Instant::now());
        } else {
            warn!("Windows does not know the workspaces yet, will retry");
        }
        self.workspaces_check_at = Some(Instant::now() + WORKSPACES_CHECK_INTERVAL);

        self.last_light_theme = Some(crate::tray::uses_light_theme());
        self.refresh_tray_icon();

        self.start_hotkeys();
        self.start_desktop_listener();
        self.organize_existing_windows_at_startup();
        self.start_window_watcher();
        self.apply_tiling_settings();
        self.last_config_mtime = settings::config_mtime();
        self.apply_popup_setting();
        self.apply_active_window_settings();
        self.sync_startup_registration();

        match ChildProcessJob::new() {
            Ok(job) => self.child_job = Some(job),
            Err(e) => error!("failed to create child process job: {e}"),
        }

        if let Some(proxy) = self.proxy.clone() {
            crate::updater::spawn_update_checker(proxy, Arc::clone(&self.config));
        }
    }

    fn hotkey_bindings(&self) -> HotkeyBindings {
        let config = self.config.lock().expect("config poisoned").clone();
        let switch = config.switch_bindings().unwrap_or_default();
        let move_window = config.move_bindings().unwrap_or_default();
        let launch = config.launch_bindings().unwrap_or_default();
        let window = config.window_bindings().unwrap_or_default();
        let remaps = config.remap_bindings().unwrap_or_default();

        let switch = switch
            .into_iter()
            .map(|(ws, hotkey)| (hotkey, HotkeyAction::SwitchWorkspace(ws)));
        let move_window = move_window
            .into_iter()
            .map(|(ws, hotkey)| (hotkey, HotkeyAction::MoveWindowToWorkspace(ws)));
        let launch = launch
            .into_iter()
            .map(|(exe, hotkey)| (hotkey, HotkeyAction::LaunchExecutable(exe)));
        let window = window
            .into_iter()
            .map(|(command, hotkey)| (hotkey, HotkeyAction::Window(command)));
        let remaps = remaps.into_iter().map(|(from, to)| {
            let to = to.map(|to| (to.modifiers, to.key.0));
            (from, HotkeyAction::Remap(to))
        });
        let mut bindings: HotkeyBindings = switch
            .chain(move_window)
            .chain(launch)
            .chain(window)
            .chain(remaps)
            .collect();
        let number_pad: HotkeyBindings = bindings
            .iter()
            .filter_map(|(hotkey, action)| Some((hotkey.on_number_pad()?, action.on_number_pad())))
            .collect();
        bindings.extend(number_pad);
        bindings
    }

    fn start_hotkeys(&mut self) {
        let Some(proxy) = self.proxy.clone() else {
            error!("event loop proxy not set before hotkey init");
            return;
        };

        let drag_proxy = proxy.clone();
        let engine = HotkeyEngine::start(
            self.hotkey_bindings(),
            move |action| {
                let _ = proxy.send_event(UserEvent::Hotkey(action));
            },
            move |event| {
                let _ = drag_proxy.send_event(UserEvent::WindowDrag(event));
            },
        );
        match engine {
            Ok(engine) => {
                engine.set_drag_with_win(self.drags_with_win());
                self.hotkeys = Some(engine);
            }

            Err(e) => error!("failed to start hotkey engine: {e}"),
        }
    }

    fn drags_with_win(&self) -> bool {
        self.config.lock().expect("config poisoned").drag_with_win
    }

    fn update_window_hotkeys(&mut self) {
        let on = self.is_tiled(self.current_workspace);
        if let Some(engine) = self
            .hotkeys
            .as_ref()
            .filter(|_| on != self.window_hotkeys_on)
        {
            engine.set_window_hotkeys(on);
            self.window_hotkeys_on = on;
        }
    }

    fn reload_hotkeys(&mut self) {
        match &self.hotkeys {
            Some(engine) => {
                engine.update(self.hotkey_bindings());
                engine.set_drag_with_win(self.drags_with_win());
            }
            None => self.start_hotkeys(),
        }
    }

    fn handle_hotkey_event(&mut self, event: HotkeyEvent) {
        match event {
            HotkeyEvent::Unavailable(hotkeys) => {
                if let Err(e) = config::save_unavailable_hotkeys(&hotkeys) {
                    warn!("failed to report unavailable hotkeys: {e}");
                }
            }
        }
    }

    /// Asks Windows instead of using `current_workspace`, which lags behind while
    /// notifications are in flight or the shell is restarting.
    fn is_on_workspace(&self, workspace: u32) -> bool {
        virtual_desktop::current_workspace_index().is_ok_and(|current| current == workspace)
    }

    fn go_to_workspace(&mut self, workspace: u32) {
        let from = virtual_desktop::current_workspace_index().unwrap_or(self.current_workspace);
        if from == workspace {
            // Already here, maybe only because Windows undid the last switch. The newest
            // request wins, so that switch must not be repeated.
            if let Some(last) = self
                .last_switch
                .as_mut()
                .filter(|last| last.to != workspace)
            {
                last.from = last.to;
                last.to = workspace;
                last.at = Instant::now();
                last.focus = None;
            }
            return;
        }
        match virtual_desktop::switch_to_workspace(workspace) {
            Ok(()) => {
                self.last_switch = Some(HotkeySwitch {
                    from,
                    to: workspace,
                    at: Instant::now(),
                    focus: None,
                });
            }
            Err(e) => warn!("failed to switch to workspace {workspace}: {e}"),
        }
    }

    /// When two switches come quickly, Windows may still be activating a window of the first
    /// workspace, which pulls the user back to it. Repeats the switch in that case.
    fn keep_last_switch(&self) {
        let Some(switch) = self.last_switch else {
            return;
        };
        if switch.at.elapsed() < SWITCH_GUARD && self.is_on_workspace(switch.from) {
            debug!("Windows went back to workspace {}", switch.from);
            if let Err(e) = virtual_desktop::switch_to_workspace(switch.to) {
                warn!("failed to switch to workspace {}: {e}", switch.to);
            }
        }
    }

    fn start_desktop_listener(&mut self) {
        let Some(proxy) = self.proxy.clone() else {
            error!("event loop proxy not set before desktop listener init");
            return;
        };

        let (tx, rx) = crossbeam_channel::unbounded();
        match virtual_desktop::listen_events(tx) {
            Ok(listener) => {
                self._desktop_listener = Some(listener);
                std::thread::spawn(move || {
                    while let Ok(event) = rx.recv() {
                        let _ = proxy.send_event(UserEvent::Desktop(event));
                    }
                });
            }
            Err(e) => error!("failed to listen for desktop events: {e}"),
        }
    }

    /// Activates a window, going to its workspace first: Windows hides the windows of the other
    /// workspaces, and a hidden window cannot be activated.
    fn show_window(&mut self, hwnd: isize) {
        // Windows pinned to all workspaces have no workspace and are always reachable.
        if let Ok(workspace) = virtual_desktop::window_workspace_index(hwnd) {
            if !self.is_on_workspace(workspace) {
                self.go_to_workspace(workspace);
                if let Some(switch) = self.last_switch.as_mut().filter(|s| s.to == workspace) {
                    switch.focus = Some(hwnd);
                }
                return;
            }
        }
        if let Err(e) = virtual_desktop::focus_window(hwnd) {
            warn!("failed to focus app window: {e}");
        }
    }

    /// Windows does not always activate a program started by a background process.
    fn focus_launched_window(&mut self, hwnd: isize, executable: &str) {
        let Some(pending) = &self.pending_launch_focus else {
            return;
        };
        if pending.until < Instant::now() {
            self.pending_launch_focus = None;
            return;
        }
        if !matches_executable(&pending.executable, executable) {
            return;
        }
        self.pending_launch_focus = None;
        if virtual_desktop::foreground_hwnd() != Some(hwnd) {
            self.show_window(hwnd);
        }
    }

    fn start_window_watcher(&mut self) {
        let Some(proxy) = self.proxy.clone() else {
            error!("event loop proxy not set before window watcher init");
            return;
        };
        self.window_watcher = Some(WindowWatcher::start(move || {
            let _ = proxy.send_event(UserEvent::WindowsChanged);
        }));
    }

    fn is_tiled(&self, workspace: u32) -> bool {
        let config = self.config.lock().expect("config poisoned");
        config.workspace_layout(workspace) == WorkspaceLayout::Tiled
    }

    fn apply_tiling_settings(&mut self) {
        let config = self.config.lock().expect("config poisoned");
        self.tiler.set_first_window_only(&config.first_window_only);
        let floating = config.app_rules.iter().filter(|rule| rule.floating);
        self.tiler
            .set_floating_programs(floating.map(|rule| rule.executable.clone()).collect());
        self.tiler.set_spacing(config.tiling_spacing);
        drop(config);
        self.schedule_tiling();
    }

    /// Places a window before it is visible, if it will stay in this workspace.
    fn prepare_window(&self, hwnd: isize) {
        if !self.is_tiled(self.current_workspace) {
            return;
        }
        let Some(pid) = process_id_for_hwnd(hwnd) else {
            return;
        };
        let Some(executable) = full_process_image_path_for_pid(pid) else {
            return;
        };
        let leaves = self
            .config
            .lock()
            .expect("config poisoned")
            .app_rules
            .iter()
            .any(|rule| {
                rule.workspace
                    .is_some_and(|ws| ws != self.current_workspace)
                    && matches_executable(&rule.executable, &executable)
            });
        if leaves || tiling::is_bgwm(&executable) {
            return;
        }
        match virtual_desktop::current_workspace_id() {
            Ok(workspace) => self.tiler.prepare(workspace, hwnd, pid, &executable),
            Err(e) => debug!("cannot prepare a window: {e}"),
        }
    }

    /// The user is already looking at the change, so nothing else is waited for.
    fn schedule_tiling_now(&mut self) {
        self.tiling_due = Some(Instant::now());
        self.tiling_check_pending = true;
    }

    fn schedule_tiling(&mut self) {
        let now = Instant::now();
        if self.tiling_due.is_none_or(|due| due > now) {
            self.tiling_due = Some(now + TILING_DELAY);
        }
        self.tiling_check_pending = true;
    }

    fn poll_tiling(&mut self) {
        if self
            .drag_due
            .take_if(|due| *due <= Instant::now())
            .is_some()
        {
            self.tiler.dragged();
        }
        // Windows only tells this to programs with a window of their own.
        if self.is_tiled(self.current_workspace) && self.tiler.work_areas_changed() {
            self.schedule_tiling();
        }
        // A new window may be about to leave this workspace.
        if self.tiling_due.is_none_or(|due| due > Instant::now())
            || !self.pending_app_routes.is_empty()
        {
            return;
        }
        self.tiling_due = std::mem::take(&mut self.tiling_check_pending)
            .then(|| Instant::now() + TILING_CHECK_DELAY);

        let current = virtual_desktop::current_workspace_index()
            .and_then(|index| Ok((index, virtual_desktop::current_workspace_id()?)));
        match current {
            Ok((index, id)) if self.is_tiled(index) => self.tiler.arrange(id),
            Ok((_, id)) => self.tiler.forget_workspace(id),
            Err(e) => warn!("failed to arrange windows: {e}"),
        }
    }

    /// When the event loop must run again even if nothing happens.
    fn next_wake(&self) -> Instant {
        let tiling_due = self
            .tiling_due
            .filter(|_| self.pending_app_routes.is_empty());
        [tiling_due, self.drag_due]
            .into_iter()
            .flatten()
            .fold(Instant::now() + BACKGROUND_POLL_INTERVAL, Instant::min)
    }

    fn handle_hotkey(&mut self, action: HotkeyAction) {
        // The newest request decides what gets the focus.
        self.pending_launch_focus = None;
        match action {
            HotkeyAction::SwitchWorkspace(ws) => {
                self.go_to_workspace(ws);
            }
            HotkeyAction::MoveWindowToWorkspace(ws) => {
                match virtual_desktop::move_focused_window_to_workspace(ws) {
                    Ok(_) => self.go_to_workspace(ws),
                    Err(e) => warn!("move window failed: {e}"),
                }
            }
            HotkeyAction::LaunchExecutable(executable) => {
                self.launch_or_focus_executable(&executable);
            }
            HotkeyAction::Window(command) => self.run_window_command(command),
            // Done by the hotkey thread.
            HotkeyAction::Remap(_) => {}
        }
    }

    fn run_window_command(&mut self, command: WindowCommand) {
        if command == WindowCommand::Close {
            // A dialog and not the program that it belongs to.
            let Some(hwnd) = virtual_desktop::active_hwnd() else {
                return;
            };
            if !may_be_closed(HWND(hwnd as *mut _)) {
                debug!("the focused window is not closed: it belongs to Windows or is a pop-up");
            } else if let Err(e) = close_window(hwnd) {
                warn!("failed to close the window: {e}");
            }
            return;
        }
        let Some(hwnd) = virtual_desktop::foreground_hwnd() else {
            return;
        };
        // Asks Windows, as `current_workspace` may lag behind.
        let current = virtual_desktop::current_workspace_index()
            .and_then(|index| Ok((index, virtual_desktop::current_workspace_id()?)));
        let workspace = match current {
            Ok((index, id)) if self.is_tiled(index) => id,
            Ok(_) => return,
            Err(e) => {
                warn!("window hotkey failed: {e}");
                return;
            }
        };
        match command {
            WindowCommand::Close => return,
            WindowCommand::ToggleFloating => self.tiler.toggle_floating(workspace, hwnd),
            WindowCommand::Focus(side) => {
                if let Some(next) = self.tiler.next_to(workspace, hwnd, side) {
                    if let Err(e) = virtual_desktop::focus_window(next) {
                        warn!("failed to select the next window: {e}");
                    }
                }
                return;
            }
            WindowCommand::Move(side) => self.tiler.move_tile(workspace, hwnd, side),
            WindowCommand::FlipSplit => self.tiler.flip_split(workspace, hwnd),
            WindowCommand::Grow => self.tiler.grow(workspace, hwnd, true),
            WindowCommand::Shrink => self.tiler.grow(workspace, hwnd, false),
        }
        self.schedule_tiling_now();
    }

    fn launch_or_focus_executable(&mut self, executable: &str) {
        let workspace = {
            let config = self.config.lock().expect("config poisoned");
            let Some(rule) = config
                .app_rules
                .iter()
                .find(|rule| rule.executable == executable)
            else {
                warn!("launch hotkey fired for unknown executable: {executable}");
                return;
            };
            rule.workspace
        };

        if let Some(hwnd) = find_main_window_for_executable(executable) {
            if let Some(workspace) = workspace {
                if let Err(e) = virtual_desktop::move_window_to_workspace(hwnd, workspace) {
                    warn!("failed to move launched app to workspace {workspace}: {e}");
                }
            }
            self.show_window(hwnd);
            return;
        }

        if let Some(workspace) = workspace {
            self.go_to_workspace(workspace);
        }

        match launch(executable) {
            Ok(_) => {
                info!("launched {executable}");
                self.pending_launch_focus = Some(PendingLaunchFocus {
                    executable: executable.to_owned(),
                    until: Instant::now() + LAUNCH_FOCUS_TIMEOUT,
                });
            }
            Err(e) => warn!("failed to launch {executable}: {e}"),
        }
    }

    /// Returns whether Windows told both the number of workspaces and the current one.
    fn refresh_workspace_state(&mut self) -> bool {
        let count = virtual_desktop::workspace_count();
        let current = virtual_desktop::current_workspace_index();
        let known = count.is_ok() && current.is_ok();
        if let Ok(count) = count {
            self.workspace_count = count;
        }
        if let Ok(current) = current {
            self.current_workspace = current.min(self.workspace_count).max(WORKSPACE_INDEX_BASE);
        }
        known
    }

    /// At sign-in BGWM starts before Explorer knows the workspaces, and no event tells when it does.
    fn poll_workspaces_at_startup(&mut self) {
        let now = Instant::now();
        if self.workspaces_check_at.is_none_or(|due| due > now) {
            return;
        }
        let before = (self.workspace_count, self.current_workspace);
        let first_answer = self.refresh_workspace_state() && self.workspaces_known_at.is_none();
        if first_answer {
            self.workspaces_known_at = Some(now);
        }
        self.workspaces_check_at = next_workspaces_check(self.workspaces_known_at, now);

        if first_answer || before != (self.workspace_count, self.current_workspace) {
            info!(
                "workspaces found after the start: {}, current {}",
                self.workspace_count, self.current_workspace
            );
            self.schedule_tray_menu_rebuild();
            self.schedule_tiling();
        }
    }

    fn schedule_tray_menu_rebuild(&mut self) {
        self.pending_tray_menu_rebuild = true;
    }

    fn poll_pending_tray_action(&mut self) {
        let Some(action) = self.pending_tray_action.take() else {
            return;
        };

        let result = match action {
            PendingTrayAction::AddWorkspace => virtual_desktop::add_workspace().map(|_| ()),
            PendingTrayAction::RemoveWorkspace => virtual_desktop::remove_current_workspace(),
        };

        match result {
            Ok(()) => {
                self.refresh_workspace_state();
                self.schedule_tray_menu_rebuild();
            }
            Err(e) => warn!("tray workspace action failed: {e}"),
        }
    }

    fn poll_pending_tray_menu_rebuild(&mut self) {
        if !self.pending_tray_menu_rebuild {
            return;
        }
        self.pending_tray_menu_rebuild = false;
        self.refresh_workspace_state();

        let icon = self.icon_for_workspace(self.current_workspace);
        if let Some(tray) = &mut self.tray {
            if let Err(e) = tray.rebuild_menu(self.workspace_count, self.current_workspace, icon) {
                warn!("failed to rebuild tray menu: {e}");
            }
        }
        self.reload_hotkeys();
    }

    fn organize_existing_windows_at_startup(&mut self) {
        self.pre_existing_pids = existing_main_window_pids();
        let foreground = virtual_desktop::foreground_hwnd();
        let app_rules = self
            .config
            .lock()
            .expect("config poisoned")
            .app_rules
            .clone();

        let mut routes = 0usize;
        for window in enumerate_main_windows() {
            for rule in &app_rules {
                if !matches_executable(&rule.executable, &window.executable_path) {
                    continue;
                }

                let Some(workspace) = rule.workspace else {
                    continue;
                };

                if virtual_desktop::window_workspace_index(window.hwnd)
                    .ok()
                    .is_some_and(|index| index == workspace)
                {
                    self.routed_processes.insert(window.pid);
                    self.routed_main_hwnd.insert(window.pid, window.hwnd);
                    break;
                }

                if self
                    .pending_app_routes
                    .iter()
                    .any(|route| route.hwnd == window.hwnd)
                {
                    break;
                }

                let switch_on_success = foreground.is_some_and(|hwnd| hwnd == window.hwnd);
                info!(
                    "startup: routing {} to workspace {workspace} (hwnd {}, pid {})",
                    window.executable, window.hwnd, window.pid
                );

                self.pending_app_routes.push(PendingAppRoute {
                    hwnd: window.hwnd,
                    pid: window.pid,
                    workspace,
                    executable: window.executable.clone(),
                    attempt: 0,
                    due: Instant::now(),
                    switch_on_success,
                });
                routes += 1;
                break;
            }
        }

        info!(
            "queued {routes} existing window(s) for startup routing ({} pre-existing process(es))",
            self.pre_existing_pids.len()
        );
    }

    fn handle_desktop_event(&mut self, event: DesktopEvent) {
        if matches!(
            event,
            DesktopEvent::DesktopChanged { .. } | DesktopEvent::WindowChanged(_)
        ) {
            self.schedule_tiling();
        }
        if matches!(event, DesktopEvent::DesktopChanged { .. }) {
            self.keep_last_switch();
            let focus = self
                .last_switch
                .filter(|s| s.at.elapsed() < SWITCH_GUARD && self.is_on_workspace(s.to))
                .and_then(|s| s.focus);
            virtual_desktop::on_desktop_changed(focus);
        }

        // Right after sign-in Windows does not know the number of workspaces yet.
        let index = virtual_desktop::workspace_index_from_event(&event);
        let count_changed = virtual_desktop::desktop_count_may_have_changed(&event)
            || index.is_some_and(|index| index > self.workspace_count);
        if count_changed {
            if let Ok(count) = virtual_desktop::workspace_count() {
                self.workspace_count = count;
            }
            self.schedule_tray_menu_rebuild();
        }

        if let Some(ws) = index {
            self.current_workspace = ws.min(self.workspace_count).max(WORKSPACE_INDEX_BASE);

            if !count_changed {
                self.refresh_tray_icon();
            }
        }
    }

    fn handle_app_window_event(&mut self, event: AppWindowEvent) {
        match event {
            AppWindowEvent::MainWindowOpening { hwnd } => self.prepare_window(hwnd),
            AppWindowEvent::WindowDragStarted { hwnd } => {
                match virtual_desktop::current_workspace_id() {
                    Ok(workspace) => {
                        self.tiler.drag_started(workspace, hwnd);
                        let (horizontal, vertical) = self.tiler.edges_to_resize(workspace, hwnd);
                        crate::hotkeys::set_resized_edges(hwnd, horizontal, vertical);
                    }
                    Err(e) => debug!("cannot follow a resize: {e}"),
                }
            }
            AppWindowEvent::WindowDragged => {
                self.drag_due.get_or_insert(Instant::now() + DRAG_STEP);
            }
            AppWindowEvent::WindowDragEnded { hwnd } => {
                self.drag_due = None;
                self.tiler.drag_ended();
                self.handle_app_window_event(AppWindowEvent::WindowChanged { hwnd });
            }
            AppWindowEvent::WindowChanged { hwnd } => {
                if self.tiler.tracks(hwnd) || is_main_window(HWND(hwnd as *mut _)) {
                    self.schedule_tiling();
                }
            }
            AppWindowEvent::FrontWindowChanged => self.schedule_tiling(),
            AppWindowEvent::WindowDestroyed { pid, hwnd } => {
                if self.tiler.forget_window(hwnd) {
                    self.schedule_tiling();
                }
                // Programs destroy helper windows while starting: only this window counts,
                // not the others of the same process.
                self.pending_app_routes.retain(|route| route.hwnd != hwnd);
                if let Some(pid) = pid {
                    if self.pre_existing_pids.contains(&pid) && !process_has_main_window(pid) {
                        self.pre_existing_pids.remove(&pid);
                    }
                }
                let routed_processes = &mut self.routed_processes;
                self.routed_main_hwnd.retain(|pid, main| {
                    let keep = *main != hwnd;
                    if !keep {
                        routed_processes.remove(pid);
                    }
                    keep
                });
            }
            AppWindowEvent::MainWindowShown { hwnd, executable } => {
                if let Some(pid) = process_id_for_hwnd(hwnd) {
                    self.tiler.window_appeared(hwnd, pid, &executable);
                }
                self.schedule_tiling_now();
                self.focus_launched_window(hwnd, &executable);
                let Some(pid) = process_id_for_hwnd(hwnd) else {
                    return;
                };
                if self.routed_processes.contains(&pid) {
                    return;
                }

                let rules = self
                    .config
                    .lock()
                    .expect("config poisoned")
                    .app_rules
                    .clone();

                for rule in rules {
                    if !matches_executable(&rule.executable, &executable) {
                        continue;
                    }

                    let Some(workspace) = rule.workspace else {
                        continue;
                    };

                    if self.pending_app_routes.iter().any(|route| route.pid == pid) {
                        break;
                    }

                    let is_new_process = !self.pre_existing_pids.contains(&pid);
                    let is_foreground =
                        virtual_desktop::foreground_hwnd().is_some_and(|fg| fg == hwnd);
                    let switch_on_success = is_new_process || is_foreground;

                    info!("routing {executable} to workspace {workspace} (hwnd {hwnd}, pid {pid})",);

                    self.pending_app_routes.push(PendingAppRoute {
                        hwnd,
                        pid,
                        workspace,
                        executable,
                        attempt: 0,
                        due: Instant::now(),
                        switch_on_success,
                    });
                    break;
                }
            }
        }
    }

    fn poll_pending_app_routes(&mut self) {
        let now = Instant::now();
        let mut completed = Vec::new();

        for (index, route) in self.pending_app_routes.iter_mut().enumerate() {
            if route.due > now {
                continue;
            }

            if !is_window_valid(route.hwnd) {
                completed.push(index);
                continue;
            }

            match virtual_desktop::move_window_to_workspace(route.hwnd, route.workspace) {
                Ok(()) => {
                    if route.switch_on_success && self.current_workspace != route.workspace {
                        if let Err(e) = virtual_desktop::switch_to_workspace_focusing(
                            route.workspace,
                            route.hwnd,
                        ) {
                            warn!("failed to switch workspace for app rule: {e}");
                        }
                    }

                    if route.attempt > 0 {
                        info!(
                            "routed {} to workspace {} after {} retries",
                            route.executable, route.workspace, route.attempt
                        );
                    }

                    self.routed_processes.insert(route.pid);
                    self.routed_main_hwnd.insert(route.pid, route.hwnd);
                    completed.push(index);
                }
                Err(e) if virtual_desktop::is_window_not_found(&e) => {
                    if route.attempt + 1 < ROUTE_RETRY_DELAYS.len() {
                        route.attempt += 1;
                        route.due = now + ROUTE_RETRY_DELAYS[route.attempt];
                    } else {
                        warn!(
                            "failed to route {} to workspace {} after {} attempts: {e}",
                            route.executable,
                            route.workspace,
                            route.attempt + 1
                        );
                        completed.push(index);
                    }
                }
                Err(e) => {
                    warn!(
                        "failed to route {} to workspace {}: {e}",
                        route.executable, route.workspace
                    );
                    completed.push(index);
                }
            }
        }

        for index in completed.into_iter().rev() {
            self.pending_app_routes.swap_remove(index);
        }
    }

    fn open_settings(&mut self) {
        let Some(job) = self.child_job.as_ref() else {
            error!("child process job not initialized");
            return;
        };
        if let Err(e) = settings::open_settings(job, &mut self.settings_child) {
            error!("failed to open settings window: {e}");
        }
    }

    fn shutdown(&mut self) {
        tiling::release_windows();
        self.popup_blocker = None;
        self.active_window = None;
        if let Some(job) = self.child_job.as_ref() {
            job.terminate_all();
        }
    }

    fn poll_config_reload(&mut self) {
        let Some(mtime) = settings::config_mtime() else {
            return;
        };

        if self.last_config_mtime.is_some_and(|prev| mtime <= prev) {
            return;
        }

        self.last_config_mtime = Some(mtime);

        match config::load() {
            Ok(updated) => {
                let startup = updated.startup.clone();
                if let Ok(mut cfg) = self.config.lock() {
                    *cfg = updated;
                }
                self.reload_hotkeys();
                self.refresh_tray_icon();
                self.apply_popup_setting();
                self.apply_active_window_settings();
                self.apply_tiling_settings();
                if let Err(e) = crate::startup::apply(&startup) {
                    warn!("startup registration sync failed: {e}");
                }
                self.hand_over_to_admin = is_process_elevated(std::process::id()) == Some(false)
                    && crate::startup::admin::hand_over(&startup);
                info!("config reloaded after settings save");
            }
            Err(e) => warn!("config reload failed: {e}"),
        }
    }

    fn apply_active_window_settings(&mut self) {
        let wanted = self
            .config
            .lock()
            .expect("config poisoned")
            .active_window
            .clone();
        if self
            .active_window
            .as_ref()
            .is_some_and(|(current, _)| *current == wanted)
        {
            return;
        }
        self.active_window = None;
        if wanted.border || wanted.focus_follows_mouse {
            match ActiveWindow::start(wanted.clone()) {
                Ok(active) => self.active_window = Some((wanted, active)),
                Err(e) => warn!("failed to follow the active window: {e}"),
            }
        }
    }

    fn apply_popup_setting(&mut self) {
        let wanted = self
            .config
            .lock()
            .expect("config poisoned")
            .hide_switch_popup;
        if wanted == self.popup_blocker.is_some() {
            return;
        }
        self.popup_blocker = None;
        if wanted {
            match SwitchPopupBlocker::start() {
                Ok(blocker) => self.popup_blocker = Some(blocker),
                Err(e) => warn!("the workspace pop-up will appear: {e}"),
            }
        }
    }

    /// A Windows update may be incompatible. Explorer must not keep crashing because of it.
    fn poll_popup_blocker(&mut self) {
        if !self
            .popup_blocker
            .as_ref()
            .is_some_and(SwitchPopupBlocker::explorer_crashed)
        {
            return;
        }
        warn!("Explorer crashed while BGWM was hiding the workspace pop-up; option turned off");
        self.popup_blocker = None;
        let mut config = self.config.lock().expect("config poisoned");
        config.hide_switch_popup = false;
        if let Err(e) = config::save(&config) {
            warn!("failed to save config: {e}");
        }
    }

    fn sync_startup_registration(&self) {
        let mut config = self.config.lock().expect("config poisoned").clone();
        match crate::startup::admin::follow_executable(&mut config.startup) {
            Ok(true) => {
                info!("administrator task now opens this copy of BGWM");
                if let Err(e) = config::save(&config) {
                    warn!("failed to save config: {e}");
                }
                *self.config.lock().expect("config poisoned") = config.clone();
            }
            Ok(false) => {}
            Err(e) => warn!("failed to update the administrator task: {e}"),
        }
        let startup = config.startup;
        if let Err(e) = crate::startup::apply(&startup) {
            warn!("startup registration sync failed: {e}");
        }
    }

    fn poll_background(&mut self) {
        let mut hotkey_events = Vec::new();
        if let Some(engine) = &self.hotkeys {
            while let Ok(event) = engine.events().try_recv() {
                hotkey_events.push(event);
            }
        }
        for event in hotkey_events {
            self.handle_hotkey_event(event);
        }

        let mut window_events = Vec::new();
        if let Some(watcher) = &self.window_watcher {
            while let Ok(event) = watcher.events().try_recv() {
                window_events.push(event);
            }
        }
        for event in window_events {
            self.handle_app_window_event(event);
        }

        self.poll_pending_app_routes();
        self.poll_tiling();
        self.update_window_hotkeys();
        self.poll_theme_change();
        self.poll_popup_blocker();
        self.poll_workspaces_at_startup();
        if self.tray_retry_at.is_some_and(|due| due <= Instant::now()) {
            self.refresh_workspace_state();
            self.schedule_tray_menu_rebuild();
            self.refresh_tray_icon();
        }
        self.poll_config_reload();
        self.refresh_settings_child();
        self.poll_pending_tray_action();
        self.poll_pending_tray_menu_rebuild();
    }

    fn poll_theme_change(&mut self) {
        let light = crate::tray::uses_light_theme();
        if self.last_light_theme == Some(light) {
            return;
        }
        self.last_light_theme = Some(light);
        self.refresh_tray_icon();
    }

    fn refresh_settings_child(&mut self) {
        let Some(child) = &mut self.settings_child else {
            return;
        };

        match child.try_wait() {
            Ok(None) => {}
            Ok(Some(_)) | Err(_) => self.settings_child = None,
        }
    }
}

impl ApplicationHandler<UserEvent> for BgwmApp {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.poll_background();
        if self.hand_over_to_admin {
            info!("giving way to BGWM as administrator");
            self.shutdown();
            event_loop.exit();
            return;
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_wake()));
    }

    fn new_events(&mut self, _event_loop: &ActiveEventLoop, cause: winit::event::StartCause) {
        if matches!(cause, winit::event::StartCause::Init) {
            self.init_services();
        }
        self.poll_background();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Hotkey(action) => self.handle_hotkey(action),
            UserEvent::Tray(_event) => {}
            // `about_to_wait` reads the events.
            UserEvent::WindowsChanged => {}
            UserEvent::WindowDrag(event) => self.handle_app_window_event(event),
            UserEvent::Menu(menu_event) => {
                let id = menu_event.id;
                if is_exit_menu(&id) {
                    self.shutdown();
                    event_loop.exit();
                    return;
                }
                if is_settings_menu(&id) {
                    self.open_settings();
                    return;
                }
                if is_add_workspace_menu(&id) {
                    self.pending_tray_action = Some(PendingTrayAction::AddWorkspace);
                    return;
                }
                if is_remove_workspace_menu(&id) {
                    self.pending_tray_action = Some(PendingTrayAction::RemoveWorkspace);
                    return;
                }
                if let Some(ws) = menu_workspace_from_id(&id) {
                    if let Err(e) = virtual_desktop::switch_to_workspace(ws) {
                        warn!("tray switch failed: {e}");
                    }
                }
            }
            UserEvent::Desktop(event) => self.handle_desktop_event(event),
            UserEvent::QuitForUpdate => {
                info!("exiting to apply update");
                self.shutdown();
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        _event: WinitWindowEvent,
    ) {
    }
}

/// Programs must not inherit administrator rights from BGWM, so Explorer starts them then.
fn launch(executable: &str) -> std::io::Result<std::process::Child> {
    if is_process_elevated(std::process::id()) == Some(true) {
        std::process::Command::new("explorer.exe")
            .arg(executable)
            .spawn()
    } else {
        std::process::Command::new(executable).spawn()
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    crate::logging::init();

    info!("starting BGWM");

    let config = config::load()?;
    let event_loop = EventLoop::<UserEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    crate::tray::install_event_forwarders(proxy.clone());

    let mut app = BgwmApp::new(config);
    app.prepare(proxy);
    event_loop.run_app(&mut app)?;
    Ok(())
}

fn next_workspaces_check(known_at: Option<Instant>, now: Instant) -> Option<Instant> {
    let settled = known_at.is_some_and(|known| now.duration_since(known) >= WORKSPACES_SETTLE_TIME);
    (!settled).then(|| now + WORKSPACES_CHECK_INTERVAL)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspaces_are_read_until_explorer_had_time_to_load_them() {
        let start = Instant::now();
        let late = start + Duration::from_secs(600);
        let next = Some(late + WORKSPACES_CHECK_INTERVAL);
        assert_eq!(next_workspaces_check(None, late), next);
        assert_eq!(next_workspaces_check(Some(late), late), next);
        assert_eq!(next_workspaces_check(Some(start), late), None);
    }

    fn app_with_pending_route(hwnd: isize, pid: u32) -> BgwmApp {
        let mut app = BgwmApp::new(Config::default());
        app.pending_app_routes.push(PendingAppRoute {
            hwnd,
            pid,
            workspace: 2,
            executable: "app.exe".into(),
            attempt: 0,
            due: Instant::now(),
            switch_on_success: true,
        });
        app
    }

    #[test]
    fn destroyed_helper_window_keeps_route_of_main_window() {
        let mut app = app_with_pending_route(10, 1);
        app.handle_app_window_event(AppWindowEvent::WindowDestroyed {
            pid: Some(1),
            hwnd: 11,
        });
        assert_eq!(app.pending_app_routes.len(), 1);
    }

    #[test]
    fn destroyed_main_window_drops_its_route() {
        let mut app = app_with_pending_route(10, 1);
        app.handle_app_window_event(AppWindowEvent::WindowDestroyed {
            pid: None,
            hwnd: 10,
        });
        assert!(app.pending_app_routes.is_empty());
    }

    #[test]
    fn process_is_routed_again_after_its_main_window_is_gone() {
        let mut app = BgwmApp::new(Config::default());
        app.routed_processes.insert(1);
        app.routed_main_hwnd.insert(1, 10);
        app.handle_app_window_event(AppWindowEvent::WindowDestroyed {
            pid: None,
            hwnd: 10,
        });
        assert!(app.routed_processes.is_empty());
        assert!(app.routed_main_hwnd.is_empty());
    }
}
