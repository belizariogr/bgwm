mod icons;

pub use icons::{uses_light_theme, workspace_icon};

use thiserror::Error;
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::core::w;
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_STATE, NIM_ADD, NIM_DELETE, NIS_HIDDEN, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};

use crate::virtual_desktop::{MAX_WORKSPACES, WORKSPACE_INDEX_BASE};

const MENU_PREFIX_WS: &str = "ws:";
const MENU_ADD_WORKSPACE: &str = "add-workspace";
const MENU_REMOVE_WORKSPACE: &str = "remove-workspace";
const MENU_SETTINGS: &str = "settings";
const MENU_EXIT: &str = "exit";

#[derive(Debug, Error)]
pub enum TrayError {
    #[error("taskbar is not ready")]
    TaskbarNotReady,
    #[error("tray icon error: {0}")]
    Icon(#[from] tray_icon::Error),
    #[error("tray menu error: {0}")]
    Menu(String),
}

/// Adds and removes a hidden icon to see whether the taskbar is up.
fn taskbar_accepts_icons() -> bool {
    // SAFETY: the window is a plain message-only window destroyed below, and `data` is a
    // fully initialized structure that outlives the calls.
    unsafe {
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            None,
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            None,
            None,
            None,
        ) else {
            return false;
        };
        let data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_STATE,
            dwState: NIS_HIDDEN,
            dwStateMask: NIS_HIDDEN,
            ..Default::default()
        };
        let accepted = Shell_NotifyIconW(NIM_ADD, &data).as_bool();
        if accepted {
            let _ = Shell_NotifyIconW(NIM_DELETE, &data);
        }
        let _ = DestroyWindow(hwnd);
        accepted
    }
}

pub struct TrayController {
    tray: TrayIcon,
    workspace_items: Vec<MenuItem>,
    settings_id: MenuId,
    exit_id: MenuId,
}

impl TrayController {
    pub fn new(
        workspace_count: u32,
        current_workspace: u32,
        current_icon: Option<crate::font_icons::IconRef>,
    ) -> Result<Self, TrayError> {
        // `TrayIconBuilder::build` leaks its window on failure, and that window would add
        // a second icon later, so do not even try before the taskbar is ready.
        if !taskbar_accepts_icons() {
            return Err(TrayError::TaskbarNotReady);
        }

        let icon = workspace_icon(current_workspace, current_icon)?;
        let (menu, workspace_items, settings_id, exit_id) =
            build_menu(workspace_count, current_workspace)?;

        let tray = TrayIconBuilder::new()
            .with_tooltip(format!("BGWM — Workspace {current_workspace}"))
            .with_icon(icon)
            .with_menu(Box::new(menu))
            .build()?;

        Ok(Self {
            tray,
            workspace_items,
            settings_id,
            exit_id,
        })
    }

    pub fn set_workspace(
        &self,
        current_workspace: u32,
        workspace_count: u32,
        current_icon: Option<crate::font_icons::IconRef>,
    ) -> Result<(), TrayError> {
        let icon = workspace_icon(current_workspace, current_icon)?;
        self.tray.set_icon(Some(icon))?;
        self.tray
            .set_tooltip(Some(format!("BGWM — Workspace {current_workspace}")))?;

        let expected_items = workspace_count.max(WORKSPACE_INDEX_BASE) as usize;
        if self.workspace_items.len() != expected_items {
            return Ok(());
        }

        for (idx, item) in self.workspace_items.iter().enumerate() {
            let ws = idx as u32 + WORKSPACE_INDEX_BASE;
            let label = if ws == current_workspace {
                format!("✓ Workspace {ws}")
            } else {
                format!("Workspace {ws}")
            };
            item.set_text(label);
        }

        Ok(())
    }

    pub fn rebuild_menu(
        &mut self,
        workspace_count: u32,
        current_workspace: u32,
        current_icon: Option<crate::font_icons::IconRef>,
    ) -> Result<(), TrayError> {
        let (menu, workspace_items, settings_id, exit_id) =
            build_menu(workspace_count, current_workspace)?;
        self.tray.set_menu(Some(Box::new(menu)));
        self.workspace_items = workspace_items;
        self.settings_id = settings_id;
        self.exit_id = exit_id;
        self.set_workspace(current_workspace, workspace_count, current_icon)
    }
}

fn build_menu(
    workspace_count: u32,
    current_workspace: u32,
) -> Result<(Menu, Vec<MenuItem>, MenuId, MenuId), TrayError> {
    let menu = Menu::new();
    let mut workspace_items = Vec::new();

    for ws in WORKSPACE_INDEX_BASE..=workspace_count.max(WORKSPACE_INDEX_BASE) {
        let label = if ws == current_workspace {
            format!("✓ Workspace {ws}")
        } else {
            format!("Workspace {ws}")
        };
        let item = MenuItem::with_id(format!("{MENU_PREFIX_WS}{ws}"), label, true, None);
        menu.append(&item)
            .map_err(|e| TrayError::Menu(e.to_string()))?;
        workspace_items.push(item);
    }

    menu.append(&PredefinedMenuItem::separator())
        .map_err(|e| TrayError::Menu(e.to_string()))?;

    let add_workspace = MenuItem::with_id(
        MENU_ADD_WORKSPACE,
        "Add workspace",
        workspace_count < MAX_WORKSPACES,
        None,
    );
    menu.append(&add_workspace)
        .map_err(|e| TrayError::Menu(e.to_string()))?;

    let remove_workspace = MenuItem::with_id(
        MENU_REMOVE_WORKSPACE,
        "Remove current workspace",
        workspace_count > WORKSPACE_INDEX_BASE,
        None,
    );
    menu.append(&remove_workspace)
        .map_err(|e| TrayError::Menu(e.to_string()))?;

    menu.append(&PredefinedMenuItem::separator())
        .map_err(|e| TrayError::Menu(e.to_string()))?;

    let settings = MenuItem::with_id(MENU_SETTINGS, "Settings", true, None);
    menu.append(&settings)
        .map_err(|e| TrayError::Menu(e.to_string()))?;

    let exit = MenuItem::with_id(MENU_EXIT, "Exit", true, None);
    menu.append(&exit)
        .map_err(|e| TrayError::Menu(e.to_string()))?;

    Ok((
        menu,
        workspace_items,
        settings.id().clone(),
        exit.id().clone(),
    ))
}

pub fn install_event_forwarders(proxy: winit::event_loop::EventLoopProxy<crate::app::UserEvent>) {
    let proxy_tray = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        let _ = proxy_tray.send_event(crate::app::UserEvent::Tray(event));
    }));

    let proxy_menu = proxy;
    MenuEvent::set_event_handler(Some(move |event| {
        let _ = proxy_menu.send_event(crate::app::UserEvent::Menu(event));
    }));
}

pub fn menu_workspace_from_id(id: &MenuId) -> Option<u32> {
    id.0.strip_prefix(MENU_PREFIX_WS)
        .and_then(|s| s.parse().ok())
}

pub fn is_settings_menu(id: &MenuId) -> bool {
    id.0 == MENU_SETTINGS
}

pub fn is_exit_menu(id: &MenuId) -> bool {
    id.0 == MENU_EXIT
}

pub fn is_add_workspace_menu(id: &MenuId) -> bool {
    id.0 == MENU_ADD_WORKSPACE
}

pub fn is_remove_workspace_menu(id: &MenuId) -> bool {
    id.0 == MENU_REMOVE_WORKSPACE
}
