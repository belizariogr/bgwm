use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui;
use eframe::egui::{Color32, CornerRadius, Margin, RichText, Stroke, Vec2};

use crate::config::{
    is_executable_full_path, ActiveWindowSettings, AppRule, Config, ConfigError, KeyRemap,
    SettingsWindow, TilingSpacing, WorkspaceLayout,
};
use crate::hotkeys::{hotkey_help_sections, WindowCommand};
use crate::process_job::ChildProcessJob;
use crate::virtual_desktop::{self, WORKSPACE_INDEX_BASE};
use windows::core::PCWSTR;
use windows::Win32::UI::WindowsAndMessaging::FindWindowW;

pub const SETTINGS_WINDOW_TITLE: &str = "BGWM Settings";
const APP_RULE_WORKSPACE_WIDTH: f32 = 150.0;
const APP_RULE_HOTKEY_WIDTH: f32 = 150.0;
const APP_RULE_LAYOUT_WIDTH: f32 = 96.0;
const APP_RULE_REMOVE_WIDTH: f32 = 44.0;
const APP_RULE_BROWSE_WIDTH: f32 = 32.0;
const APP_RULE_ROW_COLUMNS: f32 = 6.0;
/// Height of input controls inside an app-rule row.
const APP_RULE_FIELD_HEIGHT: f32 = 26.0;
/// Shared row height for the Hotkeys and App rules grids so both tabs match.
const GRID_ROW_HEIGHT: f32 = 44.0;
/// Taller row so the delete button fits comfortably.
const APP_RULE_ROW_HEIGHT: f32 = GRID_ROW_HEIGHT;
/// Square size of the trash/delete button.
const APP_RULE_DELETE_BUTTON_SIZE: f32 = 30.0;
const APP_RULE_BROWSE_BUTTON_PADDING: Vec2 = Vec2::new(6.0, 3.0);
/// Gap between the delete button and the right edge of the row.
const APP_RULE_DELETE_TRAILING_PAD: f32 = 6.0;
const EXECUTABLE_PICKER_POPUP_WIDTH: f32 = 250.0;
const WINDOW_PICKER_DEFAULT_SIZE: Vec2 = Vec2::new(520.0, 420.0);
const WINDOW_PICKER_MAX_HEIGHT_RATIO: f32 = 0.75;
const WINDOW_PICKER_MIN_LIST_HEIGHT: f32 = 160.0;
const WINDOW_PICKER_NON_LIST_HEIGHT: f32 = 120.0;
const WINDOW_PICKER_ITEM_HEIGHT: f32 = 52.0;
const HOTKEY_WORKSPACE_WIDTH: f32 = 200.0;
const HOTKEY_ROW_COLUMNS: f32 = 5.0;
/// Width reserved for the per-workspace tray-icon selector column.
const HOTKEY_ICON_WIDTH: f32 = 56.0;
/// Square size of the workspace tray-icon selector button (matches delete).
const HOTKEY_ICON_BUTTON_SIZE: f32 = 30.0;
/// Icon picker popup dimensions and grid metrics.
const ICON_PICKER_DEFAULT_SIZE: Vec2 = Vec2::new(380.0, 440.0);
const ICON_PICKER_MAX_WIDTH: f32 = 520.0;
const ICON_PICKER_CELL_SIZE: f32 = 40.0;
const ICON_PICKER_CELL_SPACING: f32 = 6.0;
/// Width reserved for the vertical scrollbar so the rightmost cell isn't clipped.
const ICON_PICKER_SCROLLBAR_ALLOWANCE: f32 = 18.0;
const HOTKEY_ROW_VERTICAL_PADDING: i8 = 10;
/// Width reserved for the per-workspace delete button column.
const HOTKEY_DELETE_WIDTH: f32 = 64.0;
/// Square size of the workspace delete (trash) button.
const HOTKEY_DELETE_BUTTON_SIZE: f32 = 30.0;
/// Gap between the delete button and the right edge of the row.
const HOTKEY_DELETE_TRAILING_PAD: f32 = 6.0;
const HEADER_ACTION_TRAILING_MARGIN: f32 = 8.0;
/// Vertical nudge for Switch/Move text fields within their row (pixels; negative = up, positive = down).
const HOTKEY_BINDING_FIELD_Y_OFFSET: f32 = -1.0;

mod executable_picker;

const ACCENT: Color32 = Color32::from_rgb(84, 192, 235);
const ACCENT_MUTED: Color32 = Color32::from_rgb(76, 219, 196);
const PANEL_FILL: Color32 = Color32::from_rgb(24, 27, 33);
const SURFACE: Color32 = Color32::from_rgb(32, 36, 44);
const SURFACE_ELEVATED: Color32 = Color32::from_rgb(40, 45, 54);
const SURFACE_INSET: Color32 = Color32::from_rgb(16, 18, 23);
const BORDER: Color32 = Color32::from_rgb(56, 62, 74);
const TEXT_MUTED: Color32 = Color32::from_rgb(156, 163, 175);
const SUCCESS: Color32 = Color32::from_rgb(74, 222, 128);
const ERROR: Color32 = Color32::from_rgb(248, 113, 113);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Hotkeys,
    KeyRemaps,
    Tiling,
    AppRules,
}

#[derive(Debug, Clone)]
enum ExecutablePickerAction {
    OpenWindowList,
    SelectedExecutable(String),
}

/// Field that the window picker fills.
#[derive(Debug, Clone, Copy)]
enum PickerTarget {
    AppRule(usize),
    FirstWindowOnly(usize),
}

pub struct SettingsApp {
    config: Config,
    /// Last startup choice for which Windows was asked for permission.
    asked_admin: Option<bool>,
    workspace_count: u32,
    active_tab: SettingsTab,
    status: Option<String>,
    error: Option<String>,
    unavailable_hotkeys: Vec<String>,
    unavailable_hotkeys_read_at: std::time::Instant,
    last_window_size: egui::Vec2,
    window_picker_target: Option<PickerTarget>,
    window_picker_generation: u64,
    window_picker_use_full_path: bool,
    pickable_windows: Vec<executable_picker::PickableWindow>,
    show_about: bool,
    icon_picker_workspace: Option<u32>,
    icon_search: String,
    icon_filter: Option<crate::font_icons::IconStyle>,
}

impl SettingsApp {
    pub fn new(config: Config) -> Self {
        let workspace_count = virtual_desktop::workspace_count().unwrap_or(4);
        let last_window_size =
            egui::vec2(config.settings_window.width, config.settings_window.height);
        Self {
            asked_admin: None,
            config,
            workspace_count,
            active_tab: SettingsTab::General,
            status: None,
            error: None,
            unavailable_hotkeys: crate::config::load_unavailable_hotkeys(),
            unavailable_hotkeys_read_at: std::time::Instant::now(),
            last_window_size,
            window_picker_target: None,
            window_picker_generation: 0,
            window_picker_use_full_path: true,
            pickable_windows: Vec::new(),
            show_about: false,
            icon_picker_workspace: None,
            icon_search: String::new(),
            icon_filter: None,
        }
    }
}

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(size) = ctx.input(|i| i.viewport().inner_rect.map(|rect| rect.size())) {
            if size.x >= 1.0 && size.y >= 1.0 {
                self.last_window_size = size;
            }
        }

        self.refresh_unavailable_hotkeys(ctx);
        self.draw_header(ctx);
        self.draw_footer(ctx);

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(PANEL_FILL))
            .show(ctx, |ui| {
                let viewport = ui.available_size();
                egui::ScrollArea::vertical()
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        ui.set_min_size(viewport);
                        egui::Frame::new()
                            .inner_margin(Margin::symmetric(24, 20))
                            .show(ui, |ui| match self.active_tab {
                                SettingsTab::General => self.draw_general_tab(ui),
                                SettingsTab::Hotkeys => {
                                    self.draw_hotkeys_tab(ui);
                                    self.draw_window_hotkeys(ui);
                                }
                                SettingsTab::KeyRemaps => self.draw_key_remaps(ui),
                                SettingsTab::Tiling => {
                                    self.draw_tiling_tab(ui);
                                    self.draw_tiling_spacing(ui);
                                    self.draw_first_window_only(ui);
                                }
                                SettingsTab::AppRules => self.draw_app_rules_tab(ui),
                            });
                    });
            });

        self.draw_window_picker(ctx);
        self.draw_icon_picker(ctx);
        self.draw_about_dialog(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        persist_settings_window_size(self.last_window_size);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        PANEL_FILL.to_normalized_gamma_f32()
    }
}

impl SettingsApp {
    /// The main process updates the list shortly after new hotkeys are saved.
    fn refresh_unavailable_hotkeys(&mut self, ctx: &egui::Context) {
        const INTERVAL: std::time::Duration = std::time::Duration::from_secs(1);
        if self.unavailable_hotkeys_read_at.elapsed() >= INTERVAL {
            self.unavailable_hotkeys = crate::config::load_unavailable_hotkeys();
            self.unavailable_hotkeys_read_at = std::time::Instant::now();
        }
        ctx.request_repaint_after(INTERVAL);
    }

    fn draw_header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("settings_header")
            .frame(
                egui::Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .inner_margin(Margin {
                        left: 0,
                        right: 0,
                        top: 18,
                        bottom: 0,
                    }),
            )
            .show(ctx, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin::symmetric(24, 0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("BGWM Settings")
                                        .size(24.0)
                                        .strong()
                                        .color(Color32::WHITE),
                                );
                                ui.add_space(2.0);
                                ui.label(
                                    RichText::new(
                                        "Manage startup, workspace hotkeys, and app routing.",
                                    )
                                    .size(14.0)
                                    .color(TEXT_MUTED),
                                );
                            });

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                                let show_hotkey_help = matches!(
                                    self.active_tab,
                                    SettingsTab::Hotkeys
                                        | SettingsTab::KeyRemaps
                                        | SettingsTab::AppRules
                                );
                                if show_hotkey_help {
                                    hotkey_help_popup(ui);
                                }

                                if let Some(status) = &self.status {
                                    if show_hotkey_help {
                                        ui.add_space(8.0);
                                    }
                                    badge(ui, status.clone(), SUCCESS);
                                }
                            });
                        });

                        // These can be long, so they get their own wrapped line.
                        let problem = self.error.clone().or_else(|| {
                            (!self.unavailable_hotkeys.is_empty())
                                .then(|| "Open BGWM as administrator.".to_string())
                        });
                        if let Some(problem) = problem {
                            ui.add_space(8.0);
                            badge(ui, problem, ERROR);
                        }
                    });

                ui.add_space(16.0);
                self.draw_tab_bar(ui);
            });
    }

    fn draw_tab_bar(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.horizontal(|ui| {
            tab_button(ui, &mut self.active_tab, SettingsTab::General, "General");
            tab_button(ui, &mut self.active_tab, SettingsTab::Hotkeys, "Hotkeys");
            tab_button(
                ui,
                &mut self.active_tab,
                SettingsTab::KeyRemaps,
                "Key remaps",
            );
            tab_button(ui, &mut self.active_tab, SettingsTab::Tiling, "Tiling");
            tab_button(ui, &mut self.active_tab, SettingsTab::AppRules, "App rules");
        });
    }

    fn draw_general_tab(&mut self, ui: &mut egui::Ui) {
        section_card(ui, "Windows startup", "", |ui| {
            let mut launch_at_login = self.config.startup.launch_at_login;
            if ui
                .checkbox(&mut launch_at_login, "Start BGWM when Windows starts")
                .changed()
            {
                self.config.startup.launch_at_login = launch_at_login;
            }
            ui.label(
                RichText::new(
                    "Runs as administrator, so hotkeys work in every window. Windows asks for permission once.",
                )
                .small()
                .color(TEXT_MUTED),
            );
        });

        section_card(ui, "Workspace switch", "", |ui| {
            let available = virtual_desktop::switch_popup::is_available();
            ui.add_enabled(
                available,
                egui::Checkbox::new(
                    &mut self.config.hide_switch_popup,
                    "Hide the Windows pop-up with the workspace name",
                ),
            );
            ui.label(
                RichText::new(if available {
                    "Windows has no setting for this, so BGWM loads a small library into Explorer. If Explorer crashes, the option is turned off."
                } else {
                    "Not available: bgwm_explorer_hook.dll is missing from the BGWM folder."
                })
                .small()
                .color(TEXT_MUTED),
            );
        });

        section_card(ui, "Moving windows", "", |ui| {
            ui.checkbox(
                &mut self.config.drag_with_win,
                "Hold Win and drag a window from anywhere: left button moves it, right button resizes it",
            );
            ui.label(
                RichText::new("Not for windows in full screen. Esc puts the window back.")
                    .small()
                    .color(TEXT_MUTED),
            );
        });

        self.draw_active_window(ui);

        section_card(ui, "Updates", "", |ui| {
            let mut auto_update = self.config.auto_update;
            if ui
                .checkbox(&mut auto_update, "Update automatically")
                .changed()
            {
                self.config.auto_update = auto_update;
            }

            ui.add_space(10.0);
            if ui.button("Check for updates now").clicked() {
                crate::updater::force_check();
                self.status = Some("Checking for updates…".into());
                self.error = None;
            }
        });
    }

    fn draw_active_window(&mut self, ui: &mut egui::Ui) {
        let settings = &mut self.config.active_window;
        section_card(ui, "Active window", "", |ui| {
            ui.checkbox(
                &mut settings.border,
                "Show a border around the active window",
            );
            ui.add_enabled_ui(settings.border, |ui| {
                egui::Grid::new("active_border_grid")
                    .num_columns(2)
                    .min_col_width(HOTKEY_WORKSPACE_WIDTH)
                    .min_row_height(GRID_ROW_HEIGHT)
                    .show(ui, |ui| {
                        ui.label(RichText::new("Color").color(Color32::WHITE));
                        ui.color_edit_button_srgb(&mut settings.border_color);
                        ui.end_row();
                        ui.label(RichText::new("Width").color(Color32::WHITE));
                        ui.add(
                            egui::Slider::new(
                                &mut settings.border_width,
                                1..=ActiveWindowSettings::MAX_BORDER_WIDTH,
                            )
                            .suffix(" px"),
                        );
                        ui.end_row();
                    });
            });
            ui.add_space(6.0);
            ui.checkbox(
                &mut settings.focus_follows_mouse,
                "Activate the window that the mouse enters",
            );
            ui.label(
                RichText::new("Not while a mouse button is held, a menu is open or a window is in full screen.")
                    .small()
                    .color(TEXT_MUTED),
            );
        });
    }

    fn draw_hotkeys_tab(&mut self, ui: &mut egui::Ui) {
        let can_add = self.workspace_count < virtual_desktop::MAX_WORKSPACES;
        let mut add_clicked = false;
        section_card_with_action(
            ui,
            "Workspace hotkeys",
            "Switch jumps to a desktop. Move relocates the focused window and switches to it.",
            |ui| {
                let response = ui
                    .add_enabled(
                        can_add,
                        egui::Button::new(
                            RichText::new("+ Add workspace").strong().color(if can_add {
                                Color32::WHITE
                            } else {
                                TEXT_MUTED
                            }),
                        )
                        .fill(SURFACE_ELEVATED)
                        .stroke(Stroke::new(1.0, BORDER)),
                    )
                    .on_hover_text("Create a new virtual desktop");
                if response.clicked() {
                    add_clicked = true;
                }
            },
            |ui| {
                let row_width = ui.available_width();
                let item_spacing = ui.spacing().item_spacing.x;
                let row_height = GRID_ROW_HEIGHT;
                let binding_width = hotkey_binding_width(row_width, item_spacing);
                let can_remove =
                    self.workspace_count.max(WORKSPACE_INDEX_BASE) > WORKSPACE_INDEX_BASE;

                let mut workspace_to_remove = None;
                let mut icon_picker_open_for = None;

                egui::Grid::new("workspace_hotkeys_grid_v2")
                    .num_columns(5)
                    .spacing([item_spacing, 4.0])
                    .min_col_width(0.0)
                    .min_row_height(row_height)
                    .striped(true)
                    .show(ui, |ui| {
                        hotkey_grid_cell(ui, [HOTKEY_WORKSPACE_WIDTH, row_height], |ui| {
                            ui.label(column_header("Workspace"));
                        });
                        hotkey_grid_cell(ui, [binding_width, row_height], |ui| {
                            ui.label(column_header("Switch"));
                        });
                        hotkey_grid_cell(ui, [binding_width, row_height], |ui| {
                            ui.label(column_header("Move"));
                        });
                        hotkey_grid_cell(ui, [HOTKEY_ICON_WIDTH, row_height], |ui| {
                            ui.with_layout(
                                egui::Layout::centered_and_justified(egui::Direction::TopDown),
                                |ui| {
                                    ui.label(column_header("Icon"));
                                },
                            );
                        });
                        hotkey_grid_cell(ui, [HOTKEY_DELETE_WIDTH, row_height], |ui| {
                            ui.label(column_header(""));
                        });
                        ui.end_row();

                        for ws in
                            WORKSPACE_INDEX_BASE..=self.workspace_count.max(WORKSPACE_INDEX_BASE)
                        {
                            let key = ws.to_string();

                            hotkey_grid_cell(ui, [HOTKEY_WORKSPACE_WIDTH, row_height], |ui| {
                                ui.label(
                                    RichText::new(format!("Workspace {ws}")).color(Color32::WHITE),
                                );
                            });

                            let switch_binding = self
                                .config
                                .switch_hotkeys
                                .get(&key)
                                .cloned()
                                .unwrap_or_default();
                            hotkey_binding_field(
                                ui,
                                binding_width,
                                row_height,
                                switch_binding,
                                "e.g. Win+2",
                                |text| {
                                    if text.trim().is_empty() {
                                        self.config.switch_hotkeys.remove(&key);
                                    } else {
                                        self.config.switch_hotkeys.insert(key.clone(), text);
                                    }
                                },
                            );

                            let move_binding = self
                                .config
                                .move_hotkeys
                                .get(&key)
                                .cloned()
                                .unwrap_or_default();
                            hotkey_binding_field(
                                ui,
                                binding_width,
                                row_height,
                                move_binding,
                                "e.g. Win+Shift+2",
                                |text| {
                                    if text.trim().is_empty() {
                                        self.config.move_hotkeys.remove(&key);
                                    } else {
                                        self.config.move_hotkeys.insert(key.clone(), text);
                                    }
                                },
                            );

                            let icon_ref = self
                                .config
                                .workspace_icons
                                .get(&key)
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .and_then(crate::font_icons::resolve);
                            ui.allocate_ui_with_layout(
                                Vec2::new(HOTKEY_ICON_WIDTH, row_height),
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| {
                                    let pad = (HOTKEY_ICON_WIDTH - HOTKEY_ICON_BUTTON_SIZE) * 0.5;
                                    ui.add_space(pad.max(0.0));
                                    if workspace_icon_button(
                                        ui,
                                        Vec2::splat(HOTKEY_ICON_BUTTON_SIZE),
                                        ws,
                                        icon_ref,
                                    )
                                    .clicked()
                                    {
                                        icon_picker_open_for = Some(ws);
                                    }
                                },
                            );

                            ui.allocate_ui_with_layout(
                                Vec2::new(HOTKEY_DELETE_WIDTH, row_height),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_space(HOTKEY_DELETE_TRAILING_PAD);
                                    let button = egui::Button::new(
                                        RichText::new("\u{1F5D1}")
                                            .size(16.0)
                                            .color(if can_remove { ERROR } else { TEXT_MUTED }),
                                    )
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::new(1.0, BORDER));
                                    let response = ui
                                        .add_enabled(
                                            can_remove,
                                            button.min_size(Vec2::splat(HOTKEY_DELETE_BUTTON_SIZE)),
                                        )
                                        .on_hover_text("Delete workspace");
                                    if response.clicked() {
                                        workspace_to_remove = Some(ws);
                                    }
                                },
                            );

                            ui.end_row();
                        }
                    });

                if let Some(ws) = icon_picker_open_for {
                    self.icon_picker_workspace = Some(ws);
                    self.icon_search.clear();
                }

                if let Some(ws) = workspace_to_remove {
                    match virtual_desktop::remove_workspace(ws) {
                        Ok(()) => {
                            self.workspace_count =
                                virtual_desktop::workspace_count().unwrap_or(self.workspace_count);
                            self.status = Some(format!("Removed workspace {ws}"));
                            self.error = None;
                        }
                        Err(e) => {
                            self.error = Some(e.to_string());
                            self.status = None;
                        }
                    }
                }
            },
        );

        if add_clicked {
            match virtual_desktop::add_workspace_without_switch() {
                Ok(index) => {
                    self.workspace_count =
                        virtual_desktop::workspace_count().unwrap_or(self.workspace_count);
                    self.status = Some(format!("Added workspace {index}"));
                    self.error = None;
                }
                Err(e) => {
                    self.error = Some(e.to_string());
                    self.status = None;
                }
            }
        }
    }

    fn draw_window_hotkeys(&mut self, ui: &mut egui::Ui) {
        section_card(
            ui,
            "Application hotkeys",
            "They act on the focused window. In floating workspaces only closing works, and Windows gets the other keys. Leave one empty to turn it off.",
            |ui| {
                let spacing = ui.spacing().item_spacing.x;
                let width = hotkey_binding_width(ui.available_width(), spacing);
                egui::Grid::new("window_hotkeys_grid")
                    .num_columns(2)
                    .min_row_height(GRID_ROW_HEIGHT)
                    .striped(true)
                    .show(ui, |ui| {
                        for command in WindowCommand::ALL {
                            ui.label(RichText::new(command.label()).color(Color32::WHITE));
                            let binding = self
                                .config
                                .window_hotkeys
                                .get(command.key())
                                .cloned()
                                .unwrap_or_default();
                            let hint = format!("e.g. {}", command.default_hotkey());
                            hotkey_binding_field(
                                ui,
                                width,
                                GRID_ROW_HEIGHT,
                                binding,
                                &hint,
                                |text| {
                                    self.config
                                        .window_hotkeys
                                        .insert(command.key().into(), text);
                                },
                            );
                            ui.end_row();
                        }
                    });
            },
        );
    }

    fn draw_key_remaps(&mut self, ui: &mut egui::Ui) {
        let mut add_clicked = false;
        let mut remove_idx = None;
        section_card_with_action(
            ui,
            "Key remaps",
            "Moves what a key or combo does to another one; the original then does nothing. Win to Win+Space: only Win+Space opens the Start menu. Leave the new key empty to disable the original.",
            |ui| {
                add_clicked = secondary_button(ui, "+ Add remap").clicked();
            },
            |ui| {
                if self.config.key_remaps.is_empty() {
                    ui.label(RichText::new("No keys are remapped.").color(TEXT_MUTED));
                }
                let spacing = ui.spacing().item_spacing.x;
                let width = hotkey_binding_width(ui.available_width(), spacing);
                for (idx, remap) in self.config.key_remaps.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let from = remap.from.clone();
                        hotkey_binding_field(ui, width, GRID_ROW_HEIGHT, from, "key, e.g. Win", |text| remap.from = text);
                        ui.label(RichText::new("to").color(TEXT_MUTED));
                        let to = remap.to.clone();
                        hotkey_binding_field(ui, width, GRID_ROW_HEIGHT, to, "new key, or empty to disable", |text| remap.to = text);
                        let remove =
                            egui::Button::new(RichText::new("\u{1F5D1}").size(16.0).color(ERROR))
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::new(1.0_f32, BORDER))
                                .min_size(Vec2::splat(APP_RULE_DELETE_BUTTON_SIZE));
                        if ui.add(remove).on_hover_text("Remove this remap").clicked() {
                            remove_idx = Some(idx);
                        }
                    });
                }
            },
        );
        if let Some(idx) = remove_idx {
            self.config.key_remaps.remove(idx);
        }
        if add_clicked {
            self.config.key_remaps.push(KeyRemap::default());
        }
    }

    fn draw_tiling_tab(&mut self, ui: &mut egui::Ui) {
        section_card(
            ui,
            "Workspace layout",
            "Tiled workspaces share the screen between their windows. In floating ones you place them.",
            |ui| {
                egui::Grid::new("workspace_layouts_grid")
                    .num_columns(2)
                    .min_col_width(HOTKEY_WORKSPACE_WIDTH)
                    .min_row_height(GRID_ROW_HEIGHT)
                    .striped(true)
                    .show(ui, |ui| {
                        for ws in
                            WORKSPACE_INDEX_BASE..=self.workspace_count.max(WORKSPACE_INDEX_BASE)
                        {
                            ui.label(
                                RichText::new(format!("Workspace {ws}")).color(Color32::WHITE),
                            );
                            let mut layout = self.config.workspace_layout(ws);
                            ui.horizontal(|ui| {
                                for (value, label) in [
                                    (WorkspaceLayout::Floating, "Floating"),
                                    (WorkspaceLayout::Tiled, "Tiled"),
                                ] {
                                    if ui.radio_value(&mut layout, value, label).changed() {
                                        self.config.workspace_layouts.insert(ws.to_string(), value);
                                    }
                                }
                            });
                            ui.end_row();
                        }
                    });
            },
        );
    }

    fn draw_tiling_spacing(&mut self, ui: &mut egui::Ui) {
        let spacing = &mut self.config.tiling_spacing;
        section_card(
            ui,
            "Spacing",
            "Space left free around the windows of tiled workspaces.",
            |ui| {
                egui::Grid::new("tiling_spacing_grid")
                    .num_columns(2)
                    .min_col_width(HOTKEY_WORKSPACE_WIDTH)
                    .min_row_height(GRID_ROW_HEIGHT)
                    .show(ui, |ui| {
                        for (label, value) in [
                            ("Screen edges", &mut spacing.outer),
                            ("Between windows", &mut spacing.inner),
                        ] {
                            ui.label(RichText::new(label).color(Color32::WHITE));
                            ui.add(egui::Slider::new(value, 0..=TilingSpacing::MAX).suffix(" px"));
                            ui.end_row();
                        }
                    });
            },
        );
    }

    fn draw_first_window_only(&mut self, ui: &mut egui::Ui) {
        let mut add_clicked = false;
        let mut remove_idx = None;
        let mut picker_action = None;
        section_card_with_action(
            ui,
            "Tile only the first window",
            "Other windows of the same process float, such as the small one for a WhatsApp call.",
            |ui| {
                add_clicked = secondary_button(ui, "+ Add program").clicked();
            },
            |ui| {
                if self.config.first_window_only.is_empty() {
                    ui.label(
                        RichText::new("No programs yet: all windows are tiled.").color(TEXT_MUTED),
                    );
                }
                for (idx, executable) in self.config.first_window_only.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let spacing = ui.spacing().item_spacing.x;
                        let buttons = 2.0 * (APP_RULE_DELETE_BUTTON_SIZE + spacing);
                        let width = ui.available_width() - buttons - APP_RULE_DELETE_TRAILING_PAD;
                        app_rule_centered_cell(ui, width, |ui| {
                            ui.add_sized(
                                [ui.available_width(), APP_RULE_FIELD_HEIGHT],
                                egui::TextEdit::singleline(executable).hint_text("e.g. app.exe"),
                            );
                        });
                        let size = Vec2::splat(APP_RULE_DELETE_BUTTON_SIZE);
                        if let Some(action) = executable_picker_button(ui, idx, size) {
                            picker_action = Some((idx, action));
                        }
                        let remove =
                            egui::Button::new(RichText::new("\u{1F5D1}").size(16.0).color(ERROR))
                                .fill(Color32::TRANSPARENT)
                                .stroke(Stroke::new(1.0_f32, BORDER))
                                .min_size(size);
                        if ui.add(remove).on_hover_text("Remove program").clicked() {
                            remove_idx = Some(idx);
                        }
                    });
                }
            },
        );

        if let Some((idx, action)) = picker_action {
            self.run_picker_action(PickerTarget::FirstWindowOnly(idx), action);
        }
        if let Some(idx) = remove_idx {
            self.config.first_window_only.remove(idx);
        }
        if add_clicked {
            self.config.first_window_only.push(String::new());
        }
    }

    fn draw_app_rules_tab(&mut self, ui: &mut egui::Ui) {
        let mut add_clicked = false;
        section_card_with_action(
            ui,
            "Launch routing",
            "For each program: the workspace of new windows, a launch hotkey, and whether its windows are tiled or float in tiled workspaces. Leave empty what you do not need.",
            |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("+ Add rule").strong().color(Color32::WHITE),
                        )
                        .fill(SURFACE_ELEVATED)
                        .stroke(Stroke::new(1.0, BORDER)),
                    )
                    .on_hover_text("Add a new launch rule")
                    .clicked()
                {
                    add_clicked = true;
                }
            },
            |ui| {
                if self.config.app_rules.is_empty() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(12.0);
                        ui.label(
                            RichText::new("No rules yet")
                                .size(17.0)
                                .strong()
                                .color(TEXT_MUTED),
                        );
                        ui.label(
                            RichText::new(
                                "Add an executable path to route new windows and optionally bind a launch hotkey.",
                            )
                            .size(14.0)
                            .color(TEXT_MUTED),
                        );
                        ui.add_space(12.0);
                    });
                } else {
                    let row_width = ui.available_width();
                    let item_spacing = ui.spacing().item_spacing.x;
                    let row_height = APP_RULE_ROW_HEIGHT;
                    let field_width = app_rule_executable_width(row_width, item_spacing);

                    let mut remove_idx = None;
                    let mut picker_actions = Vec::new();

                    egui::Grid::new("app_rules_grid")
                        .num_columns(APP_RULE_ROW_COLUMNS as usize)
                        .spacing([item_spacing, 4.0])
                        .min_col_width(0.0)
                        .min_row_height(APP_RULE_ROW_HEIGHT)
                        .striped(true)
                        .show(ui, |ui| {
                            ui.add_sized(
                                [field_width, row_height],
                                egui::Label::new(column_header("Executable")),
                            );
                            ui.add_sized([APP_RULE_BROWSE_WIDTH, row_height], egui::Label::new(""));
                            ui.add_sized(
                                [APP_RULE_WORKSPACE_WIDTH, row_height],
                                egui::Label::new(column_header("Move to Workspace")),
                            );
                            ui.add_sized(
                                [APP_RULE_HOTKEY_WIDTH, row_height],
                                egui::Label::new(column_header("Hotkey")),
                            );
                            ui.add_sized(
                                [APP_RULE_LAYOUT_WIDTH, row_height],
                                egui::Label::new(column_header("Windows")),
                            );
                            ui.add_sized([APP_RULE_REMOVE_WIDTH, row_height], egui::Label::new(""));
                            ui.end_row();

                            for (idx, rule) in self.config.app_rules.iter_mut().enumerate() {
                                app_rule_centered_cell(ui, field_width, |ui| {
                                    ui.add_sized(
                                        [ui.available_width(), APP_RULE_FIELD_HEIGHT],
                                        egui::TextEdit::singleline(&mut rule.executable)
                                            .hint_text(r"C:\Apps\app.exe"),
                                    );
                                });
                                let browse_size = Vec2::splat(APP_RULE_DELETE_BUTTON_SIZE);
                                if let Some(action) =
                                    app_rule_centered_cell(ui, APP_RULE_DELETE_BUTTON_SIZE, |ui| {
                                        executable_picker_button(ui, idx, browse_size)
                                    })
                                {
                                    picker_actions.push((idx, action));
                                }
                                app_rule_centered_cell(ui, APP_RULE_WORKSPACE_WIDTH, |ui| {
                                    let id = ui.id().with(("app_rule_workspace", idx));
                                    let mut workspace_text = ui.memory_mut(|mem| {
                                        mem.data
                                            .get_temp_mut_or_insert_with(id, || {
                                                rule.workspace
                                                    .map(|ws| ws.to_string())
                                                    .unwrap_or_default()
                                            })
                                            .clone()
                                    });
                                    let response = ui.add_sized(
                                        [ui.available_width(), APP_RULE_FIELD_HEIGHT],
                                        egui::TextEdit::singleline(&mut workspace_text)
                                            .hint_text("none")
                                            .horizontal_align(egui::Align::Center),
                                    );
                                    if response.changed() {
                                        ui.memory_mut(|mem| {
                                            *mem.data.get_temp_mut_or(id, workspace_text.clone()) =
                                                workspace_text.clone();
                                        });
                                        let trimmed = workspace_text.trim();
                                        rule.workspace = if trimmed.is_empty() {
                                            None
                                        } else {
                                            trimmed.parse().ok()
                                        };
                                    }
                                });
                                app_rule_centered_cell(ui, APP_RULE_HOTKEY_WIDTH, |ui| {
                                    ui.add_sized(
                                        [ui.available_width(), APP_RULE_FIELD_HEIGHT],
                                        egui::TextEdit::singleline(&mut rule.launch_hotkey)
                                            .hint_text("e.g. Win+D")
                                            .horizontal_align(egui::Align::Center),
                                    );
                                });
                                app_rule_centered_cell(ui, APP_RULE_LAYOUT_WIDTH, |ui| {
                                    let label =
                                        |floating| if floating { "Floating" } else { "Tiled" };
                                    egui::ComboBox::from_id_salt(("app_rule_layout", idx))
                                        .width(ui.available_width())
                                        .selected_text(label(rule.floating))
                                        .show_ui(ui, |ui| {
                                            for value in [false, true] {
                                                ui.selectable_value(
                                                    &mut rule.floating,
                                                    value,
                                                    label(value),
                                                );
                                            }
                                        });
                                });
                                ui.allocate_ui_with_layout(
                                    Vec2::new(APP_RULE_REMOVE_WIDTH, APP_RULE_ROW_HEIGHT),
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.add_space(APP_RULE_DELETE_TRAILING_PAD);
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("\u{1F5D1}")
                                                        .size(16.0)
                                                        .color(ERROR),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .stroke(Stroke::new(1.0, BORDER))
                                                .min_size(Vec2::splat(APP_RULE_DELETE_BUTTON_SIZE)),
                                            )
                                            .on_hover_text("Delete rule")
                                            .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                    },
                                );
                                ui.end_row();
                            }
                        });

                    for (idx, action) in picker_actions {
                        self.run_picker_action(PickerTarget::AppRule(idx), action);
                    }

                    if let Some(idx) = remove_idx {
                        self.config.app_rules.remove(idx);
                    }
                }
            },
        );

        if add_clicked {
            self.config.app_rules.push(AppRule {
                executable: String::new(),
                workspace: None,
                launch_hotkey: String::new(),
                floating: false,
            });
        }
    }

    /// `None` if the row was removed meanwhile.
    fn picker_field(&mut self, target: PickerTarget) -> Option<&mut String> {
        match target {
            PickerTarget::AppRule(idx) => self
                .config
                .app_rules
                .get_mut(idx)
                .map(|rule| &mut rule.executable),
            PickerTarget::FirstWindowOnly(idx) => self.config.first_window_only.get_mut(idx),
        }
    }

    fn run_picker_action(&mut self, target: PickerTarget, action: ExecutablePickerAction) {
        let Some(field) = self.picker_field(target) else {
            return;
        };
        match action {
            ExecutablePickerAction::OpenWindowList => {
                let exe = field.trim();
                // The folder of Store apps changes with every update, so tiling prefers names.
                self.window_picker_use_full_path = if exe.is_empty() {
                    matches!(target, PickerTarget::AppRule(_))
                } else {
                    is_executable_full_path(exe)
                };
                self.pickable_windows = executable_picker::list_pickable_windows();
                self.window_picker_target = Some(target);
                self.window_picker_generation = unique_window_picker_generation()
                    .unwrap_or_else(|| self.window_picker_generation.wrapping_add(1));
            }
            ExecutablePickerAction::SelectedExecutable(exe) => *field = exe,
        }
    }

    fn draw_window_picker(&mut self, ctx: &egui::Context) {
        let Some(target) = self.window_picker_target else {
            return;
        };

        let mut open = true;
        let mut selected_executable = None;
        let mut cancel = false;
        let use_full_path = &mut self.window_picker_use_full_path;
        let windows = self.pickable_windows.clone();
        let picker_id = egui::Id::new(("window_picker", self.window_picker_generation));
        let picker_max_height = self.last_window_size.y * WINDOW_PICKER_MAX_HEIGHT_RATIO;
        let picker_default_size = Vec2::new(WINDOW_PICKER_DEFAULT_SIZE.x, picker_max_height);
        egui::Window::new("Select window")
            .id(picker_id)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(picker_default_size)
            .max_height(picker_max_height)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Choose a window to fill the executable field.")
                        .color(TEXT_MUTED),
                );
                ui.add_space(8.0);
                ui.checkbox(use_full_path, "Use full executable path")
                    .on_hover_text(
                        "When enabled, the full path is used (e.g. C:\\Apps\\chrome.exe). \
                         When disabled, only the file name is used (e.g. chrome.exe).",
                    );
                ui.add_space(8.0);

                if windows.is_empty() {
                    ui.label(RichText::new("No suitable windows found.").color(TEXT_MUTED));
                } else {
                    let max_list_height =
                        (picker_max_height - WINDOW_PICKER_NON_LIST_HEIGHT).max(80.0);
                    let min_list_height = WINDOW_PICKER_MIN_LIST_HEIGHT.min(max_list_height);
                    let list_height = (ui.available_height() - WINDOW_PICKER_NON_LIST_HEIGHT)
                        .clamp(min_list_height, max_list_height);
                    egui::Frame::new()
                        .fill(SURFACE_INSET)
                        .stroke(Stroke::new(1.0, BORDER))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(8))
                        .show(ui, |ui| {
                            ui.set_min_height(list_height);
                            egui::ScrollArea::vertical()
                                .max_height(list_height)
                                .auto_shrink([false; 2])
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    for window in windows {
                                        let display_exe = if *use_full_path {
                                            &window.full_path
                                        } else {
                                            &window.executable
                                        };
                                        if window_picker_list_item(ui, &window.title, display_exe)
                                            .clicked()
                                        {
                                            selected_executable = Some(display_exe.clone());
                                        }
                                        ui.add_space(4.0);
                                    }
                                });
                        });
                }

                ui.add_space(4.0);
                if ui
                    .add(
                        egui::Button::new(RichText::new("Cancel").color(Color32::WHITE))
                            .fill(SURFACE_ELEVATED)
                            .stroke(Stroke::new(1.0, BORDER)),
                    )
                    .clicked()
                {
                    cancel = true;
                }
                ui.add_space(1.0);
            });

        if let Some(exe) = selected_executable {
            if let Some(field) = self.picker_field(target) {
                *field = exe;
            }
            self.window_picker_target = None;
        } else if cancel || !open {
            self.window_picker_target = None;
        }
    }

    fn draw_icon_picker(&mut self, ctx: &egui::Context) {
        let Some(ws) = self.icon_picker_workspace else {
            return;
        };
        let key = ws.to_string();
        let current = self.config.workspace_icons.get(&key).cloned();

        let mut open = true;
        // None => no change, Some(None) => reset to number, Some(Some) => set icon spec.
        let mut selection: Option<Option<String>> = None;
        let picker_id = egui::Id::new(("icon_picker_window", ws));

        egui::Window::new(format!("Tray icon — Workspace {ws}"))
            .id(picker_id)
            .open(&mut open)
            .collapsible(false)
            .resizable(true)
            .default_size(ICON_PICKER_DEFAULT_SIZE)
            .max_width(ICON_PICKER_MAX_WIDTH)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("Pick an icon shown in the tray for this workspace.")
                        .color(TEXT_MUTED),
                );
                ui.add_space(8.0);
                ui.add(
                    egui::TextEdit::singleline(&mut self.icon_search)
                        .hint_text("Search icons…")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(8.0);

                ui.horizontal(|ui| {
                    style_filter_chip(ui, &mut self.icon_filter, None, "All");
                    for style in crate::font_icons::IconStyle::ALL {
                        style_filter_chip(ui, &mut self.icon_filter, Some(style), style.label());
                    }
                });
                ui.add_space(8.0);

                let search = self.icon_search.trim().to_lowercase();
                let style_filter = self.icon_filter;
                let filtered: Vec<&crate::font_icons::Icon> = crate::font_icons::icons()
                    .iter()
                    .filter(|icon| style_filter.is_none_or(|s| icon.style == s))
                    .filter(|icon| search.is_empty() || icon.name.contains(&search))
                    .collect();

                // Item 0 is always the default (workspace number).
                let total = 1 + filtered.len();

                egui::Frame::new()
                    .fill(SURFACE_INSET)
                    .stroke(Stroke::new(1.0, BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(8))
                    .show(ui, |ui| {
                        // Compute the grid layout from the *actual* content width
                        // (already excludes the frame margin) minus the scrollbar,
                        // so the row fits the box exactly and nothing is clipped.
                        let avail_w = (ui.available_width() - ICON_PICKER_SCROLLBAR_ALLOWANCE)
                            .max(ICON_PICKER_CELL_SIZE);
                        let cols = (((avail_w + ICON_PICKER_CELL_SPACING)
                            / (ICON_PICKER_CELL_SIZE + ICON_PICKER_CELL_SPACING))
                            .floor() as usize)
                            .max(1);
                        let rows = total.div_ceil(cols);

                        // Distribute the leftover horizontal space so the cells span
                        // the full box width evenly (coherent with the block width).
                        let h_spacing = if cols > 1 {
                            ((avail_w - cols as f32 * ICON_PICKER_CELL_SIZE) / (cols - 1) as f32)
                                .max(ICON_PICKER_CELL_SPACING)
                        } else {
                            ICON_PICKER_CELL_SPACING
                        };
                        // Set spacing *before* `show_rows` so its row-height math
                        // (row_height_sans_spacing + item_spacing.y) matches the
                        // actual rendered rows; otherwise the virtualized range and
                        // total height disagree, leaving gaps.
                        ui.spacing_mut().item_spacing =
                            Vec2::new(h_spacing, ICON_PICKER_CELL_SPACING);
                        egui::ScrollArea::vertical()
                            .auto_shrink([false; 2])
                            .show_rows(ui, ICON_PICKER_CELL_SIZE, rows, |ui, range| {
                                for row in range {
                                    ui.horizontal(|ui| {
                                        for col in 0..cols {
                                            let index = row * cols + col;
                                            if index >= total {
                                                break;
                                            }
                                            if index == 0 {
                                                let label = RichText::new(ws.to_string())
                                                    .size(15.0)
                                                    .strong()
                                                    .color(Color32::WHITE);
                                                if icon_grid_cell(
                                                    ui,
                                                    label,
                                                    current.is_none(),
                                                    "Workspace number (default)",
                                                )
                                                .clicked()
                                                {
                                                    selection = Some(None);
                                                }
                                            } else {
                                                let icon = filtered[index - 1];
                                                let spec = icon.spec();
                                                let selected = current.as_deref() == Some(&spec);
                                                let label = RichText::new(icon.ch.to_string())
                                                    .font(icon_font_id(18.0, icon.style))
                                                    .color(Color32::WHITE);
                                                let tooltip = format!(
                                                    "{} · {}",
                                                    icon.name,
                                                    icon.style.label()
                                                );
                                                if icon_grid_cell(ui, label, selected, &tooltip)
                                                    .clicked()
                                                {
                                                    selection = Some(Some(spec));
                                                }
                                            }
                                        }
                                    });
                                }
                            });
                    });
            });

        if let Some(choice) = selection {
            match choice {
                Some(name) => {
                    self.config.workspace_icons.insert(key, name);
                }
                None => {
                    self.config.workspace_icons.remove(&key);
                }
            }
            self.icon_picker_workspace = None;
        } else if !open {
            self.icon_picker_workspace = None;
        }
    }

    fn draw_about_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }

        let mut open = true;
        let window_frame = egui::Frame::window(&ctx.style())
            .inner_margin(Margin {
                left: 16,
                right: 16,
                top: 12,
                bottom: 8,
            })
            .fill(PANEL_FILL)
            .stroke(Stroke::new(1.0, BORDER));
        egui::Window::new("About BGWM")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .auto_sized()
            .frame(window_frame)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_max_width(320.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("Better Windows Workspaces Manager")
                            .size(16.0)
                            .strong()
                            .color(Color32::WHITE),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                            .size(13.0)
                            .color(TEXT_MUTED),
                    );
                });

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(8.0);

                ui.label(
                    RichText::new("Developer")
                        .size(14.0)
                        .strong()
                        .color(ACCENT_MUTED),
                );
                ui.add_space(4.0);
                ui.label(RichText::new("Belizário G. Ribeiro Filho").color(Color32::WHITE));
                ui.add_space(2.0);
                ui.hyperlink_to(
                    "github.com/belizariogr/bgwm",
                    "https://github.com/belizariogr/bgwm",
                );

                ui.add_space(6.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), 32.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let prev_padding = ui.spacing().button_padding;
                        ui.spacing_mut().button_padding = Vec2::new(10.0, 10.0);
                        if secondary_button(ui, "Close").clicked() {
                            self.show_about = false;
                        }
                        ui.spacing_mut().button_padding = prev_padding;
                    },
                );
                ui.add_space(1.0);
            });

        if !open {
            self.show_about = false;
        }
    }

    fn draw_footer(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("settings_actions")
            .frame(
                egui::Frame::new()
                    .fill(SURFACE)
                    .stroke(Stroke::new(1.0, BORDER))
                    .inner_margin(Margin::symmetric(24, 14)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if secondary_button(ui, "About").clicked() {
                        self.show_about = true;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if primary_button(ui, "Save & Apply").clicked() {
                            match self.apply() {
                                Ok(()) => {
                                    self.status = Some("Settings saved and applied".into());
                                    self.error = None;
                                }
                                Err(e) => {
                                    self.error = Some(e.to_string());
                                    self.status = None;
                                }
                            }
                        }

                        ui.add_space(8.0);

                        if secondary_button(ui, "Refresh desktop count").clicked() {
                            match virtual_desktop::workspace_count() {
                                Ok(count) => {
                                    self.workspace_count = count;
                                    self.status = Some(format!("Detected {count} workspaces"));
                                    self.error = None;
                                }
                                Err(e) => self.error = Some(e.to_string()),
                            }
                        }
                    });
                });
            });
    }

    fn apply(&mut self) -> Result<(), ConfigError> {
        self.config
            .key_remaps
            .retain(|remap| !(remap.from.trim().is_empty() && remap.to.trim().is_empty()));
        self.config.settings_window =
            SettingsWindow::clamp(self.last_window_size.x, self.last_window_size.y);
        self.config.validate()?;
        let permission = self.update_admin_task();
        crate::config::save(&self.config)?;
        crate::startup::apply(&self.config.startup)
            .map_err(|e| ConfigError::Validation(e.to_string()))?;
        permission.map_err(|e| {
            ConfigError::Validation(format!(
                "Saved, but BGWM could not be set to start as administrator: {e}"
            ))
        })
    }

    /// Creates or deletes the task that opens BGWM as administrator with Windows.
    fn update_admin_task(&mut self) -> Result<(), crate::startup::StartupError> {
        let startup = &mut self.config.startup;
        let wanted = startup.launch_at_login;
        if wanted == crate::startup::admin::is_enabled(startup) || self.asked_admin == Some(wanted)
        {
            return Ok(());
        }
        self.asked_admin = Some(wanted);
        crate::startup::admin::set_enabled(startup, wanted)
    }
}

fn unique_window_picker_generation() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_nanos() as u64)
}

fn apply_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);

    let visuals = build_app_visuals();
    ctx.set_visuals_of(egui::Theme::Dark, visuals.clone());
    ctx.set_visuals_of(egui::Theme::Light, visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(10.0, 10.0);
    style.spacing.button_padding = Vec2::new(14.0, 8.0);
    style.text_styles.insert(
        egui::TextStyle::Body,
        egui::FontId::new(15.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        egui::FontId::new(15.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Small,
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Heading,
        egui::FontId::new(20.0, egui::FontFamily::Proportional),
    );
    ctx.set_style_of(egui::Theme::Dark, style.clone());
    ctx.set_style_of(egui::Theme::Light, style);
}

fn build_app_visuals() -> egui::Visuals {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL_FILL;
    visuals.window_fill = PANEL_FILL;
    visuals.extreme_bg_color = Color32::from_rgb(18, 20, 24);
    visuals.faint_bg_color = SURFACE_ELEVATED;
    visuals.widgets.noninteractive.bg_fill = SURFACE;
    visuals.widgets.inactive.bg_fill = SURFACE_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(48, 54, 64);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT.gamma_multiply(0.45));
    visuals.widgets.active.bg_fill = Color32::from_rgb(54, 60, 72);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT.gamma_multiply(0.65));
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.35);
    visuals.hyperlink_color = ACCENT;
    visuals.warn_fg_color = Color32::from_rgb(251, 191, 36);
    visuals.error_fg_color = ERROR;
    visuals
}

fn window_picker_truncated_galley(
    ui: &egui::Ui,
    text: &str,
    font_id: egui::FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_owned(), font_id, color, max_width);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_width);
    ui.painter().layout_job(job)
}

fn window_picker_list_item(ui: &mut egui::Ui, title: &str, executable: &str) -> egui::Response {
    let width = ui.available_width();
    let response = ui.allocate_response(
        egui::vec2(width, WINDOW_PICKER_ITEM_HEIGHT),
        egui::Sense::click(),
    );
    let rect = response.rect;
    let visuals = ui.visuals();
    let bg = if response.is_pointer_button_down_on() {
        visuals.widgets.active.bg_fill
    } else if response.hovered() {
        visuals.widgets.hovered.bg_fill
    } else {
        Color32::TRANSPARENT
    };

    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    }

    let text_x = rect.left() + 10.0;
    let title_y = rect.top() + 8.0;
    let exe_y = title_y + 20.0;
    let max_width = (rect.width() - 20.0).max(0.0);
    let title_font = egui::TextStyle::Body.resolve(ui.style());
    let exe_font = egui::FontId::new(12.0, egui::FontFamily::Proportional);
    let painter = ui.painter();

    let title_galley =
        window_picker_truncated_galley(ui, title, title_font, Color32::WHITE, max_width);
    let exe_galley =
        window_picker_truncated_galley(ui, executable, exe_font, TEXT_MUTED, max_width);

    painter.galley(egui::pos2(text_x, title_y), title_galley, Color32::WHITE);
    painter.galley(egui::pos2(text_x, exe_y), exe_galley, TEXT_MUTED);

    response
}

fn section_card(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    section_card_with_action(ui, title, subtitle, |_| {}, add_contents);
}

fn section_card_with_action<R>(
    ui: &mut egui::Ui,
    title: &str,
    subtitle: &str,
    header_action: impl FnOnce(&mut egui::Ui),
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, BORDER))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(title)
                        .size(17.0)
                        .strong()
                        .color(Color32::WHITE),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(HEADER_ACTION_TRAILING_MARGIN);
                    header_action(ui);
                });
            });
            if !subtitle.is_empty() {
                ui.add_space(4.0);
                ui.label(RichText::new(subtitle).size(14.0).color(TEXT_MUTED));
                ui.add_space(14.0);
            } else {
                ui.add_space(12.0);
            }
            ui.separator();
            ui.add_space(12.0);
            add_contents(ui)
        })
        .inner
}

fn tab_button(ui: &mut egui::Ui, active: &mut SettingsTab, tab: SettingsTab, label: &str) {
    let selected = *active == tab;
    let fill = if selected {
        ACCENT.gamma_multiply(0.22)
    } else {
        Color32::TRANSPARENT
    };
    let stroke = if selected {
        Stroke::new(1.0, ACCENT.gamma_multiply(0.8))
    } else {
        Stroke::new(1.0, BORDER)
    };
    let text_color = if selected { Color32::WHITE } else { TEXT_MUTED };

    if ui
        .add(
            egui::Button::new(RichText::new(label).strong().color(text_color))
                .fill(fill)
                .stroke(stroke)
                .corner_radius(CornerRadius {
                    nw: 8,
                    ne: 8,
                    sw: 0,
                    se: 0,
                }),
        )
        .clicked()
    {
        *active = tab;
    }
}

fn badge(ui: &mut egui::Ui, text: String, color: Color32) {
    egui::Frame::new()
        .fill(color.gamma_multiply(0.18))
        .stroke(Stroke::new(1.0, color.gamma_multiply(0.55)))
        .corner_radius(CornerRadius::same(24))
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text).size(13.0).strong().color(color)).wrap());
        });
}

fn column_header(text: &str) -> RichText {
    RichText::new(text).size(13.0).strong().color(TEXT_MUTED)
}

/// Allocates an app-rule grid cell of the standard row height and vertically
/// centers `add_contents` (sized to `APP_RULE_FIELD_HEIGHT`) within it.
fn app_rule_centered_cell<R>(
    ui: &mut egui::Ui,
    width: f32,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let (_id, rect) = ui.allocate_space(Vec2::new(width, APP_RULE_ROW_HEIGHT));
    let mut child_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    add_contents(&mut child_ui)
}

fn app_rule_executable_width(row_width: f32, item_spacing: f32) -> f32 {
    let fixed = APP_RULE_BROWSE_WIDTH
        + APP_RULE_WORKSPACE_WIDTH
        + APP_RULE_HOTKEY_WIDTH
        + APP_RULE_LAYOUT_WIDTH
        + APP_RULE_REMOVE_WIDTH
        + item_spacing * (APP_RULE_ROW_COLUMNS - 1.0);
    (row_width - fixed).max(120.0)
}

fn hotkey_binding_width(row_width: f32, item_spacing: f32) -> f32 {
    let fixed = HOTKEY_WORKSPACE_WIDTH
        + HOTKEY_ICON_WIDTH
        + HOTKEY_DELETE_WIDTH
        + item_spacing * (HOTKEY_ROW_COLUMNS - 1.0);
    ((row_width - fixed) / 2.0).max(120.0)
}

fn hotkey_grid_cell(
    ui: &mut egui::Ui,
    size: impl Into<Vec2>,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let size: Vec2 = size.into();
    let (_id, rect) = ui.allocate_space(size);

    let mut child_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    egui::Frame::NONE
        .inner_margin(Margin::symmetric(0, HOTKEY_ROW_VERTICAL_PADDING))
        .show(&mut child_ui, add_contents);
}

fn hotkey_binding_field(
    ui: &mut egui::Ui,
    width: f32,
    row_height: f32,
    binding: String,
    hint: &str,
    on_change: impl FnOnce(String),
) {
    let field_height = ui.spacing().interact_size.y;
    hotkey_grid_cell(ui, Vec2::new(width, row_height), |ui| {
        let mut text = binding;
        let inner = ui.available_rect_before_wrap();
        let top = inner.center().y - field_height * 0.5 + HOTKEY_BINDING_FIELD_Y_OFFSET;
        let response = ui.put(
            egui::Rect::from_min_size(
                egui::pos2(inner.min.x, top),
                egui::vec2(width, field_height),
            ),
            egui::TextEdit::singleline(&mut text).hint_text(hint),
        );
        if response.changed() {
            on_change(text);
        }
    });
}

fn executable_picker_button(
    ui: &mut egui::Ui,
    rule_idx: usize,
    size: Vec2,
) -> Option<ExecutablePickerAction> {
    let popup_id = ui.id().with(("exe_picker", rule_idx));
    let prev_padding = ui.spacing().button_padding;
    ui.spacing_mut().button_padding = APP_RULE_BROWSE_BUTTON_PADDING;
    let response = ui
        .add(
            egui::Button::new(RichText::new("...").size(16.0).color(ACCENT).strong())
                .fill(SURFACE_ELEVATED)
                .stroke(Stroke::new(1.0, BORDER))
                .min_size(size),
        )
        .on_hover_text("Select executable");
    ui.spacing_mut().button_padding = prev_padding;

    if response.clicked() {
        ui.memory_mut(|mem| mem.toggle_popup(popup_id));
    }

    let mut action = None;
    egui::popup::popup_below_widget(
        ui,
        popup_id,
        &response,
        egui::PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.set_min_width(EXECUTABLE_PICKER_POPUP_WIDTH);
            if ui.button("Select window").clicked() {
                action = Some(ExecutablePickerAction::OpenWindowList);
            }
            if ui.button("Select executable…").clicked() {
                if let Some(exe) = executable_picker::pick_executable_file() {
                    action = Some(ExecutablePickerAction::SelectedExecutable(exe));
                }
            }
        },
    );
    action
}

fn icon_font_id(size: f32, style: crate::font_icons::IconStyle) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name(style.family().into()))
}

fn workspace_icon_button(
    ui: &mut egui::Ui,
    size: Vec2,
    workspace: u32,
    icon: Option<crate::font_icons::IconRef>,
) -> egui::Response {
    let label = match icon {
        Some(icon) => RichText::new(icon.ch.to_string())
            .font(icon_font_id(16.0, icon.style))
            .color(Color32::WHITE),
        None => RichText::new(workspace.to_string())
            .size(15.0)
            .strong()
            .color(Color32::WHITE),
    };
    ui.add(
        egui::Button::new(label)
            .fill(SURFACE_ELEVATED)
            .stroke(Stroke::new(1.0, BORDER))
            .min_size(size),
    )
    .on_hover_text("Choose tray icon")
}

fn icon_grid_cell(
    ui: &mut egui::Ui,
    label: RichText,
    selected: bool,
    tooltip: &str,
) -> egui::Response {
    let stroke = if selected {
        Stroke::new(1.0, ACCENT)
    } else {
        Stroke::new(1.0, BORDER)
    };
    let fill = if selected {
        ACCENT.gamma_multiply(0.22)
    } else {
        SURFACE_ELEVATED
    };
    // Zero the button padding and force an exact square so every cell has the
    // same width regardless of how wide the glyph is.
    let prev_padding = ui.spacing().button_padding;
    ui.spacing_mut().button_padding = Vec2::ZERO;
    let response = ui.add_sized(
        Vec2::splat(ICON_PICKER_CELL_SIZE),
        egui::Button::new(label)
            .fill(fill)
            .stroke(stroke)
            .min_size(Vec2::splat(ICON_PICKER_CELL_SIZE)),
    );
    ui.spacing_mut().button_padding = prev_padding;
    response.on_hover_text(tooltip)
}

fn style_filter_chip(
    ui: &mut egui::Ui,
    current: &mut Option<crate::font_icons::IconStyle>,
    value: Option<crate::font_icons::IconStyle>,
    label: &str,
) {
    let selected = *current == value;
    let text_color = if selected { Color32::WHITE } else { TEXT_MUTED };
    let fill = if selected {
        ACCENT.gamma_multiply(0.22)
    } else {
        SURFACE_ELEVATED
    };
    let stroke = if selected {
        Stroke::new(1.0, ACCENT.gamma_multiply(0.8))
    } else {
        Stroke::new(1.0, BORDER)
    };
    if ui
        .add(
            egui::Button::new(RichText::new(label).strong().color(text_color))
                .fill(fill)
                .stroke(stroke),
        )
        .clicked()
    {
        *current = value;
    }
}

fn install_icon_font(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for style in crate::font_icons::IconStyle::ALL {
        let family = style.family();
        fonts.font_data.insert(
            family.to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(style.font_ttf())),
        );
        fonts.families.insert(
            egui::FontFamily::Name(family.into()),
            vec![family.to_owned()],
        );
    }
    ctx.set_fonts(fonts);
}

fn hotkey_help_button(ui: &mut egui::Ui) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new("?").size(17.0).strong().color(ACCENT))
            .fill(SURFACE_ELEVATED)
            .stroke(Stroke::new(1.0, ACCENT.gamma_multiply(0.5)))
            .corner_radius(CornerRadius::same(14))
            .min_size(Vec2::splat(28.0)),
    )
    .on_hover_text("Available hotkey tokens")
}

fn hotkey_help_popup(ui: &mut egui::Ui) {
    let popup_id = ui.id().with("hotkey_help_popup");
    let help_response = hotkey_help_button(ui);
    if help_response.clicked() {
        ui.memory_mut(|mem| mem.toggle_popup(popup_id));
    }

    egui::popup::popup_below_widget(
        ui,
        popup_id,
        &help_response,
        egui::PopupCloseBehavior::CloseOnClickOutside,
        |ui| {
            ui.set_min_width(360.0);
            ui.label(
                RichText::new("Hotkey reference")
                    .size(17.0)
                    .strong()
                    .color(Color32::WHITE),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Combine tokens with +. Example: Win+Shift+2")
                    .size(13.0)
                    .color(TEXT_MUTED),
            );
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(10.0);

            for section in hotkey_help_sections() {
                ui.label(
                    RichText::new(section.title)
                        .size(14.0)
                        .strong()
                        .color(ACCENT_MUTED),
                );
                ui.add_space(6.0);

                for entry in section.entries {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(entry.primary).color(Color32::WHITE));
                        if !entry.aliases.is_empty() {
                            ui.label(
                                RichText::new(format!("({})", entry.aliases.join(", ")))
                                    .size(13.0)
                                    .color(TEXT_MUTED),
                            );
                        }
                    });
                }

                ui.add_space(10.0);
            }
        },
    );
}

fn primary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(
            RichText::new(label)
                .strong()
                .color(Color32::from_rgb(16, 24, 32)),
        )
        .fill(ACCENT)
        .stroke(Stroke::new(1.0, ACCENT_MUTED.gamma_multiply(0.6))),
    )
}

fn secondary_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).color(Color32::WHITE))
            .fill(SURFACE_ELEVATED)
            .stroke(Stroke::new(1.0, BORDER)),
    )
}

fn load_app_icon() -> Option<egui::IconData> {
    let bytes = include_bytes!("../../assets/icon/bgwm.ico");
    let image = image::load_from_memory(bytes).ok()?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    Some(egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    })
}

fn persist_settings_window_size(size: egui::Vec2) {
    if size.x < 1.0 || size.y < 1.0 {
        return;
    }

    let clamped = SettingsWindow::clamp(size.x, size.y);
    match crate::config::load() {
        Ok(mut config) => {
            if config.settings_window == clamped {
                return;
            }
            config.settings_window = clamped;
            if let Err(e) = crate::config::save(&config) {
                tracing::warn!("failed to save settings window size: {e}");
            }
        }
        Err(e) => tracing::warn!("failed to load config for settings window size: {e}"),
    }
}

/// Without its own identity, the taskbar ignores the window icon and uses the one Explorer
/// cached for the executable, which can be blank after an update replaces the file.
fn use_own_taskbar_identity() {
    use windows::core::w;
    use windows::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

    // SAFETY: the string is a static, null-terminated literal.
    if let Err(e) = unsafe { SetCurrentProcessExplicitAppUserModelID(w!("BGWM.Settings")) } {
        tracing::warn!("failed to set the taskbar identity: {e}");
    }
}

/// Runs the settings UI in its own process (separate winit EventLoop).
pub fn run_standalone() -> Result<(), eframe::Error> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("bgwm=info")),
        )
        .init();

    if settings_window_is_open() {
        focus_settings_window();
        return Ok(());
    }

    use_own_taskbar_identity();

    let config = crate::config::load().map_err(|e| {
        eframe::Error::AppCreation(Box::new(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            e.to_string(),
        )))
    })?;

    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([config.settings_window.width, config.settings_window.height])
        .with_title(SETTINGS_WINDOW_TITLE);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        SETTINGS_WINDOW_TITLE,
        native_options,
        Box::new(|cc| {
            apply_theme(&cc.egui_ctx);
            install_icon_font(&cc.egui_ctx);
            Ok(Box::new(SettingsApp::new(config)))
        }),
    )
}

pub fn settings_window_is_open() -> bool {
    unsafe {
        let title: Vec<u16> = SETTINGS_WINDOW_TITLE
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        matches!(
            FindWindowW(None, PCWSTR(title.as_ptr())),
            Ok(hwnd) if !hwnd.0.is_null()
        )
    }
}

pub fn focus_settings_window() -> bool {
    virtual_desktop::focus_window_by_title(SETTINGS_WINDOW_TITLE)
}

fn settings_process_running(child: &mut Option<std::process::Child>) -> bool {
    let Some(process) = child else {
        return false;
    };

    match process.try_wait() {
        Ok(None) => true,
        Ok(Some(_)) | Err(_) => {
            *child = None;
            false
        }
    }
}

pub fn open_settings(
    job: &ChildProcessJob,
    settings_child: &mut Option<std::process::Child>,
) -> Result<(), std::io::Error> {
    if settings_window_is_open() {
        focus_settings_window();
        return Ok(());
    }

    if settings_process_running(settings_child) {
        return Ok(());
    }

    spawn_settings_process(job, settings_child)
}

pub fn spawn_settings_process(
    job: &ChildProcessJob,
    settings_child: &mut Option<std::process::Child>,
) -> Result<(), std::io::Error> {
    let exe = std::env::current_exe()?;
    let child = std::process::Command::new(exe).arg("--settings").spawn()?;
    job.assign_child(&child);
    *settings_child = Some(child);
    Ok(())
}

pub fn config_mtime() -> Option<SystemTime> {
    std::fs::metadata(crate::config::config_path())
        .ok()
        .and_then(|meta| meta.modified().ok())
}
