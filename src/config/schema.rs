use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use thiserror::Error;

use crate::hotkeys::{Hotkey, WindowCommand};

pub const CONFIG_VERSION: u32 = 1;

const MIN_SETTINGS_WINDOW_WIDTH: f32 = 480.0;
const MIN_SETTINGS_WINDOW_HEIGHT: f32 = 360.0;
const MAX_SETTINGS_WINDOW_WIDTH: f32 = 3840.0;
const MAX_SETTINGS_WINDOW_HEIGHT: f32 = 2160.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SettingsWindow {
    pub width: f32,
    pub height: f32,
}

impl Default for SettingsWindow {
    fn default() -> Self {
        Self {
            width: 820.0,
            height: 620.0,
        }
    }
}

impl SettingsWindow {
    pub fn clamp(width: f32, height: f32) -> Self {
        Self {
            width: width.clamp(MIN_SETTINGS_WINDOW_WIDTH, MAX_SETTINGS_WINDOW_WIDTH),
            height: height.clamp(MIN_SETTINGS_WINDOW_HEIGHT, MAX_SETTINGS_WINDOW_HEIGHT),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct StartupSettings {
    #[serde(default)]
    pub launch_at_login: bool,
    /// Copy of BGWM that a scheduled task opens as administrator (see `startup::admin`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_executable: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AppRule {
    /// Full path to the executable (legacy configs may store only the `.exe` name).
    pub executable: String,
    /// 1-based workspace index shown in the UI. `None` disables launch routing.
    pub workspace: Option<u32>,
    /// Hotkey to launch or focus this app. Empty string disables the binding.
    #[serde(default)]
    pub launch_hotkey: String,
    /// Its windows float in tiled workspaces until the user tiles them.
    #[serde(default)]
    pub floating: bool,
}

/// Moves what a key or combo does to another one.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeyRemap {
    /// Does nothing any more, unless the function of another key moves here.
    pub from: String,
    /// Does what `from` did. Empty: nothing does.
    #[serde(default)]
    pub to: String,
}

/// How the windows of a workspace are placed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum WorkspaceLayout {
    /// Where the user and the programs put them.
    Floating,
    /// Arranged by BGWM so that they share the screen.
    #[default]
    Tiled,
}

/// Space left free in tiled workspaces, in pixels of the screen.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct TilingSpacing {
    /// Between the windows and the edges of the screen.
    pub outer: u32,
    /// Between one window and the next.
    pub inner: u32,
}

impl TilingSpacing {
    pub const MAX: u32 = 100;
}

impl Default for TilingSpacing {
    fn default() -> Self {
        Self { outer: 8, inner: 8 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ActiveWindowSettings {
    /// Draws a border around the window that has the focus.
    pub border: bool,
    /// Red, green and blue.
    pub border_color: [u8; 3],
    /// In pixels.
    pub border_width: u32,
    /// Activates the window that the mouse enters.
    pub focus_follows_mouse: bool,
}

impl ActiveWindowSettings {
    pub const MAX_BORDER_WIDTH: u32 = 20;
}

impl Default for ActiveWindowSettings {
    fn default() -> Self {
        Self {
            border: false,
            border_color: [0x00, 0x78, 0xD4],
            border_width: 3,
            focus_follows_mouse: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Config {
    pub version: u32,
    /// 1-based workspace index → hotkey string.
    pub switch_hotkeys: HashMap<String, String>,
    /// 1-based workspace index → hotkey string.
    pub move_hotkeys: HashMap<String, String>,
    /// `WindowCommand::key` → hotkey string. Empty turns it off.
    #[serde(default)]
    pub window_hotkeys: HashMap<String, String>,
    #[serde(default)]
    pub key_remaps: Vec<KeyRemap>,
    /// 1-based workspace index → icon spec (`"<style>:<name>"`) shown in the tray.
    /// Missing/empty means the workspace number is rendered instead.
    #[serde(default)]
    pub workspace_icons: HashMap<String, String>,
    /// 1-based workspace index → layout. Missing means tiled.
    #[serde(default)]
    pub workspace_layouts: HashMap<String, WorkspaceLayout>,
    /// Executables (see `matches_executable`) of which only the first window of
    /// each process is tiled.
    #[serde(default)]
    pub first_window_only: Vec<String>,
    #[serde(default)]
    pub tiling_spacing: TilingSpacing,
    pub app_rules: Vec<AppRule>,
    #[serde(default)]
    pub settings_window: SettingsWindow,
    #[serde(default)]
    pub startup: StartupSettings,
    /// When enabled, BGWM checks GitHub for newer releases on launch.
    #[serde(default = "default_auto_update")]
    pub auto_update: bool,
    /// Dragging a window from anywhere while Win is held moves it, or resizes it with the right button.
    #[serde(default)]
    pub drag_with_win: bool,
    #[serde(default)]
    pub active_window: ActiveWindowSettings,
    /// Loads a small library into Explorer that stops the pop-up with the workspace name.
    #[serde(default)]
    pub hide_switch_popup: bool,
}

fn default_auto_update() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        let mut switch_hotkeys = HashMap::new();
        let mut move_hotkeys = HashMap::new();
        for i in 1..=9 {
            switch_hotkeys.insert(i.to_string(), format!("Win+{i}"));
            move_hotkeys.insert(i.to_string(), format!("Win+Shift+{i}"));
        }
        Self {
            version: CONFIG_VERSION,
            switch_hotkeys,
            move_hotkeys,
            window_hotkeys: WindowCommand::ALL
                .iter()
                .map(|command| (command.key().into(), command.default_hotkey().into()))
                .collect(),
            key_remaps: Vec::new(),
            workspace_icons: HashMap::new(),
            workspace_layouts: HashMap::new(),
            first_window_only: Vec::new(),
            tiling_spacing: TilingSpacing::default(),
            app_rules: Vec::new(),
            settings_window: SettingsWindow::default(),
            startup: StartupSettings::default(),
            auto_update: default_auto_update(),
            drag_with_win: false,
            active_window: ActiveWindowSettings::default(),
            hide_switch_popup: false,
        }
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("config validation failed: {0}")]
    Validation(String),
    #[error("failed to read/write {path}: {source}")]
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

impl Config {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.version != CONFIG_VERSION {
            return Err(ConfigError::Validation(format!(
                "unsupported config version {} (expected {CONFIG_VERSION})",
                self.version
            )));
        }

        let mut seen = Vec::new();
        for (ws, binding) in &self.switch_hotkeys {
            validate_workspace_key(ws)?;
            if binding.trim().is_empty() {
                continue;
            }
            let hotkey = Hotkey::parse(binding).map_err(|e| {
                ConfigError::Validation(format!("invalid switch hotkey for workspace {ws}: {e}"))
            })?;
            if seen.contains(&hotkey) {
                return Err(ConfigError::Validation(format!(
                    "duplicate hotkey binding: {binding}"
                )));
            }
            seen.push(hotkey);
        }

        for (ws, binding) in &self.move_hotkeys {
            validate_workspace_key(ws)?;
            if binding.trim().is_empty() {
                continue;
            }
            let hotkey = Hotkey::parse(binding).map_err(|e| {
                ConfigError::Validation(format!("invalid move hotkey for workspace {ws}: {e}"))
            })?;
            if seen.contains(&hotkey) {
                return Err(ConfigError::Validation(format!(
                    "duplicate hotkey binding: {binding}"
                )));
            }
            seen.push(hotkey);
        }

        for (command, hotkey) in self.window_bindings()? {
            if seen.contains(&hotkey) {
                return Err(ConfigError::Validation(format!(
                    "duplicate hotkey binding: {}",
                    self.window_hotkey(command)
                )));
            }
            seen.push(hotkey);
        }

        for (hotkey, _) in self.remap_bindings()? {
            if seen.contains(&hotkey) {
                return Err(ConfigError::Validation(format!(
                    "duplicate hotkey binding: {}",
                    hotkey.display
                )));
            }
            seen.push(hotkey);
        }

        for rule in &self.app_rules {
            if rule.executable.trim().is_empty() {
                return Err(ConfigError::Validation(
                    "app rule executable cannot be empty".into(),
                ));
            }
            if rule.workspace == Some(0) {
                return Err(ConfigError::Validation(
                    "app rule workspace must be >= 1 when set".into(),
                ));
            }
            if rule.workspace.is_none() && rule.launch_hotkey.trim().is_empty() && !rule.floating {
                return Err(ConfigError::Validation(format!(
                    "app rule for {} must define a workspace, a launch hotkey or floating windows",
                    rule.executable
                )));
            }
            if rule.launch_hotkey.trim().is_empty() {
                continue;
            }
            let hotkey = Hotkey::parse(&rule.launch_hotkey).map_err(|e| {
                ConfigError::Validation(format!(
                    "invalid launch hotkey for {}: {e}",
                    rule.executable
                ))
            })?;
            if seen.contains(&hotkey) {
                return Err(ConfigError::Validation(format!(
                    "duplicate hotkey binding: {}",
                    rule.launch_hotkey
                )));
            }
            seen.push(hotkey);
        }

        if self
            .first_window_only
            .iter()
            .any(|exe| exe.trim().is_empty())
        {
            return Err(ConfigError::Validation(
                "choose the executable of each tiling exception".into(),
            ));
        }

        if self.tiling_spacing.outer.max(self.tiling_spacing.inner) > TilingSpacing::MAX {
            return Err(ConfigError::Validation(format!(
                "tiling spacing must be at most {} pixels",
                TilingSpacing::MAX
            )));
        }

        let width = self.active_window.border_width;
        if !(1..=ActiveWindowSettings::MAX_BORDER_WIDTH).contains(&width) {
            return Err(ConfigError::Validation(format!(
                "the border of the active window must have 1 to {} pixels",
                ActiveWindowSettings::MAX_BORDER_WIDTH
            )));
        }

        for ws in self
            .workspace_icons
            .keys()
            .chain(self.workspace_layouts.keys())
        {
            validate_workspace_key(ws)?;
        }

        if self.settings_window.width < MIN_SETTINGS_WINDOW_WIDTH
            || self.settings_window.width > MAX_SETTINGS_WINDOW_WIDTH
            || self.settings_window.height < MIN_SETTINGS_WINDOW_HEIGHT
            || self.settings_window.height > MAX_SETTINGS_WINDOW_HEIGHT
        {
            return Err(ConfigError::Validation(
                "settings window size out of allowed range".into(),
            ));
        }

        Ok(())
    }

    pub fn switch_bindings(&self) -> Result<Vec<(u32, Hotkey)>, ConfigError> {
        let mut out = Vec::new();
        for (ws, binding) in &self.switch_hotkeys {
            if binding.trim().is_empty() {
                continue;
            }
            let ws: u32 = ws
                .parse()
                .map_err(|_| ConfigError::Validation(format!("invalid workspace key: {ws}")))?;
            let hotkey = Hotkey::parse(binding).map_err(|e| {
                ConfigError::Validation(format!("invalid switch hotkey for workspace {ws}: {e}"))
            })?;
            out.push((ws, hotkey));
        }
        out.sort_by_key(|(ws, _)| *ws);
        Ok(out)
    }

    pub fn move_bindings(&self) -> Result<Vec<(u32, Hotkey)>, ConfigError> {
        let mut out = Vec::new();
        for (ws, binding) in &self.move_hotkeys {
            if binding.trim().is_empty() {
                continue;
            }
            let ws: u32 = ws
                .parse()
                .map_err(|_| ConfigError::Validation(format!("invalid workspace key: {ws}")))?;
            let hotkey = Hotkey::parse(binding).map_err(|e| {
                ConfigError::Validation(format!("invalid move hotkey for workspace {ws}: {e}"))
            })?;
            out.push((ws, hotkey));
        }
        out.sort_by_key(|(ws, _)| *ws);
        Ok(out)
    }

    /// For files written before a command existed. Its default is left out if the user already has
    /// that hotkey for something else.
    pub fn add_missing_window_hotkeys(&mut self) {
        for command in WindowCommand::ALL {
            if self.window_hotkeys.contains_key(command.key()) {
                continue;
            }
            let default = Hotkey::parse(command.default_hotkey()).ok();
            let is_used = self
                .switch_hotkeys
                .values()
                .chain(self.move_hotkeys.values())
                .chain(self.window_hotkeys.values())
                .chain(
                    self.key_remaps
                        .iter()
                        .flat_map(|remap| [&remap.from, &remap.to]),
                )
                .chain(self.app_rules.iter().map(|rule| &rule.launch_hotkey))
                .any(|used| Hotkey::parse(used).ok() == default);
            let hotkey = if is_used {
                ""
            } else {
                command.default_hotkey()
            };
            self.window_hotkeys
                .insert(command.key().into(), hotkey.into());
        }
    }

    /// What each pressed key types instead; `None` is nothing.
    pub fn remap_bindings(&self) -> Result<Vec<(Hotkey, Option<Hotkey>)>, ConfigError> {
        let parse = |text: &str| {
            Hotkey::parse_key(text)
                .map_err(|e| ConfigError::Validation(format!("invalid key remap \"{text}\": {e}")))
        };
        let mut moved = Vec::new();
        let mut bindings = Vec::new();
        for remap in &self.key_remaps {
            let from = parse(&remap.from)?;
            if moved.contains(&from) {
                return Err(ConfigError::Validation(format!("{from} is remapped twice")));
            }
            if !remap.to.trim().is_empty() {
                let to = parse(&remap.to)?;
                if from == to {
                    return Err(ConfigError::Validation(format!(
                        "{} is remapped to itself",
                        remap.from
                    )));
                }
                bindings.push((to, Some(from.clone())));
            }
            moved.push(from);
        }
        let is_typed = |key: &Hotkey| {
            bindings
                .iter()
                .any(|(_, typed)| typed.as_ref() == Some(key))
        };
        let essential = moved
            .iter()
            .chain(bindings.iter().map(|(pressed, _)| pressed))
            .find(|key| key.is_essential() && !is_typed(key));
        if let Some(key) = essential {
            return Err(ConfigError::Validation(format!(
                "no key would do what {key} does, which is needed for typing: remap {key} to another key too"
            )));
        }
        for from in moved {
            if !bindings.iter().any(|(pressed, _)| *pressed == from) {
                bindings.push((from, None));
            }
        }
        Ok(bindings)
    }

    /// Empty if it is turned off.
    pub fn window_hotkey(&self, command: WindowCommand) -> &str {
        self.window_hotkeys
            .get(command.key())
            .map_or("", |hotkey| hotkey.trim())
    }

    pub fn window_bindings(&self) -> Result<Vec<(WindowCommand, Hotkey)>, ConfigError> {
        WindowCommand::ALL
            .into_iter()
            .filter(|command| !self.window_hotkey(*command).is_empty())
            .map(|command| {
                let hotkey = Hotkey::parse(self.window_hotkey(command)).map_err(|e| {
                    ConfigError::Validation(format!(
                        "invalid hotkey for \"{}\": {e}",
                        command.label()
                    ))
                })?;
                Ok((command, hotkey))
            })
            .collect()
    }

    /// Icon spec (`"<style>:<name>"`) configured for a 1-based workspace, if any.
    pub fn workspace_icon(&self, workspace: u32) -> Option<&str> {
        self.workspace_icons
            .get(&workspace.to_string())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
    }

    pub fn workspace_layout(&self, workspace: u32) -> WorkspaceLayout {
        self.workspace_layouts
            .get(&workspace.to_string())
            .copied()
            .unwrap_or_default()
    }

    pub fn launch_bindings(&self) -> Result<Vec<(String, Hotkey)>, ConfigError> {
        let mut out = Vec::new();
        for rule in &self.app_rules {
            if rule.launch_hotkey.trim().is_empty() {
                continue;
            }
            let hotkey = Hotkey::parse(&rule.launch_hotkey).map_err(|e| {
                ConfigError::Validation(format!(
                    "invalid launch hotkey for {}: {e}",
                    rule.executable
                ))
            })?;
            out.push((rule.executable.clone(), hotkey));
        }
        out.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(out)
    }
}

fn validate_workspace_key(key: &str) -> Result<(), ConfigError> {
    let ws: u32 = key
        .parse()
        .map_err(|_| ConfigError::Validation(format!("invalid workspace key: {key}")))?;
    if ws == 0 {
        return Err(ConfigError::Validation(
            "workspace index must be >= 1".into(),
        ));
    }
    Ok(())
}

pub fn executable_basename(path_or_name: &str) -> String {
    path_or_name
        .trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn is_executable_full_path(path_or_name: &str) -> bool {
    let trimmed = path_or_name.trim();
    trimmed.contains('\\') || trimmed.contains('/')
}

fn normalize_executable_path(path: &str) -> String {
    path.trim().replace('/', "\\").to_ascii_lowercase()
}

/// Matches a configured rule against a running process executable path.
///
/// When the rule stores a full path, only that exact executable matches.
/// When the rule stores only a file name, any process with the same file name matches.
pub fn matches_executable(rule_exe: &str, process_path: &str) -> bool {
    let rule = rule_exe.trim();
    if rule.is_empty() {
        return false;
    }

    if is_executable_full_path(rule) {
        is_executable_full_path(process_path)
            && normalize_executable_path(rule) == normalize_executable_path(process_path)
    } else {
        let rule_base = executable_basename(rule);
        let process_base = executable_basename(process_path);
        !rule_base.is_empty() && rule_base == process_base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiling_spacing_has_defaults_and_a_limit() {
        let mut json = serde_json::to_value(Config::default()).unwrap();
        json["tiling_spacing"] = serde_json::json!({ "inner": 0 });
        let mut config: Config = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(config.tiling_spacing, TilingSpacing { outer: 8, inner: 0 });

        json.as_object_mut().unwrap().remove("tiling_spacing");
        let old: Config = serde_json::from_value(json).unwrap();
        assert_eq!(old.tiling_spacing, TilingSpacing::default());

        config.tiling_spacing.outer = TilingSpacing::MAX;
        assert!(config.validate().is_ok());
        config.tiling_spacing.outer += 1;
        assert!(config.validate().is_err());
    }

    #[test]
    fn default_config_round_trip() {
        let config = Config::default();
        let json = serde_json::to_string(&config).unwrap();
        let loaded: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(config, loaded);
        loaded.validate().unwrap();
    }

    #[test]
    fn rejects_duplicate_hotkeys() {
        let mut config = Config::default();
        config.move_hotkeys.insert("1".into(), "Win+1".into());
        assert!(config.validate().is_err());
    }

    #[test]
    fn old_files_get_the_default_window_hotkeys_unless_taken() {
        let command = WindowCommand::ToggleFloating;
        let mut config = Config::default();
        config.window_hotkeys.clear();
        config.add_missing_window_hotkeys();
        assert_eq!(config, Config::default());

        config.window_hotkeys.clear();
        config
            .switch_hotkeys
            .insert("1".into(), "shift+win+f".into());
        config.add_missing_window_hotkeys();
        assert_eq!(config.window_hotkey(command), "");
        config.validate().unwrap();

        // Turned off by the user.
        let mut config = Config::default();
        config
            .window_hotkeys
            .insert(command.key().into(), "".into());
        config.add_missing_window_hotkeys();
        let bindings = config.window_bindings().unwrap();
        assert!(bindings.iter().all(|(other, _)| *other != command));
    }

    fn with_remaps(remaps: &[(&str, &str)]) -> Config {
        Config {
            key_remaps: remaps
                .iter()
                .map(|(from, to)| KeyRemap {
                    from: (*from).into(),
                    to: (*to).into(),
                })
                .collect(),
            ..Config::default()
        }
    }

    #[test]
    fn key_remaps_are_validated() {
        let config = with_remaps(&[
            ("Win+H", ""),
            ("CapsLock", ""),
            ("A", "B"),
            ("B", "A"),
            ("Win", "Win+Space"),
        ]);
        config.validate().unwrap();
        let json = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&json).unwrap(), config);
        // Twice, used for something else, wrong, to itself, or needed for typing.
        for wrong in [
            &[("Win+H", ""), ("win+h", "F1")][..],
            &[("F1", "F3"), ("F2", "F3")],
            &[("Win+1", "F1")],
            &[("F1", "Win+1")],
            &[("Win+", "F1")],
            &[("", "F1")],
            &[("F1", "Ctrl")],
            &[("F1", "f1")],
            &[("A", "")],
            &[("Shift+A", "")],
            &[("CapsLock", "Escape")],
        ] {
            assert!(with_remaps(wrong).validate().is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn remap_moves_the_function_of_a_key() {
        let key = |text| Hotkey::parse_key(text).unwrap();
        let bindings = |remaps| with_remaps(remaps).remap_bindings().unwrap();
        assert_eq!(
            bindings(&[("Win", "Win+Space"), ("Win+H", "")]),
            [
                (key("Win+Space"), Some(key("Win"))),
                (key("Win"), None),
                (key("Win+H"), None),
            ]
        );
        // Swapped: both still do something.
        assert_eq!(
            bindings(&[("A", "B"), ("B", "A")]),
            [(key("B"), Some(key("A"))), (key("A"), Some(key("B")))]
        );
    }

    #[test]
    fn window_hotkeys_are_validated() {
        let mut config = Config::default();
        for wrong in ["Win+1", "nonsense+"] {
            config
                .window_hotkeys
                .insert("toggle_floating".into(), wrong.into());
            assert!(config.validate().is_err());
        }
    }

    #[test]
    fn matches_executable_by_name() {
        assert!(matches_executable(
            "chrome.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe"
        ));
        assert!(!matches_executable("firefox.exe", "chrome.exe"));
    }

    #[test]
    fn matches_executable_full_path_exact_only() {
        let chrome = r"C:\Program Files\Google\Chrome\Application\chrome.exe";
        let chromium = r"C:\Tools\chromium\chrome.exe";
        assert!(matches_executable(chrome, chrome));
        assert!(!matches_executable(chrome, chromium));
        assert!(!matches_executable(chrome, "chrome.exe"));
    }

    #[test]
    fn matches_executable_full_path_case_insensitive() {
        assert!(matches_executable(
            r"C:\Apps\MyApp.exe",
            r"c:\apps\myapp.exe"
        ));
    }

    #[test]
    fn matches_executable_filename_matches_any_path() {
        assert!(matches_executable(
            "chrome.exe",
            r"C:\Program Files\Google\Chrome\Application\chrome.exe"
        ));
        assert!(matches_executable(
            "chrome.exe",
            r"C:\Tools\chromium\chrome.exe"
        ));
    }

    #[test]
    fn launch_only_rule_without_workspace_is_valid() {
        let mut config = Config::default();
        config.app_rules.push(AppRule {
            executable: r"C:\Apps\launch.exe".into(),
            workspace: None,
            launch_hotkey: "Win+Alt+L".into(),
            floating: false,
        });
        config.validate().unwrap();
    }

    #[test]
    fn rule_without_workspace_or_launch_hotkey_is_invalid() {
        let mut config = Config::default();
        config.app_rules.push(AppRule {
            executable: r"C:\Apps\orphan.exe".into(),
            workspace: None,
            launch_hotkey: String::new(),
            floating: false,
        });
        assert!(config.validate().is_err());
        config.app_rules[0].floating = true;
        config.validate().unwrap();
        let json = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&json).unwrap(), config);
    }

    #[test]
    fn app_rules_of_older_files_are_tiled() {
        let rule: AppRule =
            serde_json::from_str(r#"{"executable":"a.exe","workspace":1}"#).unwrap();
        assert!(!rule.floating);
    }

    #[test]
    fn launch_hotkey_must_be_unique() {
        let mut config = Config::default();
        config.app_rules.push(AppRule {
            executable: r"C:\Apps\a.exe".into(),
            workspace: Some(1),
            launch_hotkey: "Win+A".into(),
            floating: false,
        });
        config.app_rules.push(AppRule {
            executable: r"C:\Apps\b.exe".into(),
            workspace: Some(2),
            launch_hotkey: "Win+A".into(),
            floating: false,
        });
        assert!(config.validate().is_err());
    }

    #[test]
    fn settings_window_defaults_when_missing_from_json() {
        let json = r#"{"version":1,"switch_hotkeys":{},"move_hotkeys":{},"app_rules":[]}"#;
        let config: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(config.settings_window, SettingsWindow::default());
        assert_eq!(config.startup, StartupSettings::default());
        assert!(!config.drag_with_win);
        assert_eq!(config.active_window, ActiveWindowSettings::default());
        assert_eq!(config.workspace_layout(1), WorkspaceLayout::Tiled);
        config.validate().unwrap();
    }

    #[test]
    fn active_window_round_trip_and_validation() {
        let mut config = Config::default();
        config.active_window.border = true;
        config.active_window.border_color = [255, 128, 0];
        let json = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&json).unwrap(), config);
        for (width, is_valid) in [(0, false), (1, true), (20, true), (21, false)] {
            config.active_window.border_width = width;
            assert_eq!(config.validate().is_ok(), is_valid, "{width}");
        }
        // A file with only some of the fields.
        let partial: ActiveWindowSettings = serde_json::from_str(r#"{"border":true}"#).unwrap();
        assert!(partial.border);
        assert_eq!(partial.border_width, 3);
    }

    #[test]
    fn workspace_layout_round_trip() {
        let mut config = Config::default();
        config
            .workspace_layouts
            .insert("2".into(), WorkspaceLayout::Floating);
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains(r#""workspace_layouts":{"2":"floating"}"#));
        let loaded: Config = serde_json::from_str(&json).unwrap();
        loaded.validate().unwrap();
        assert_eq!(loaded.workspace_layout(1), WorkspaceLayout::Tiled);
        assert_eq!(loaded.workspace_layout(2), WorkspaceLayout::Floating);
    }

    #[test]
    fn first_window_only_round_trip_and_validation() {
        let mut config = Config::default();
        config.first_window_only.push("chat.exe".into());
        config.validate().unwrap();
        let json = serde_json::to_string(&config).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&json).unwrap(), config);
        config.first_window_only.push(" ".into());
        assert!(config.validate().is_err());
    }

    #[test]
    fn workspace_layout_needs_a_valid_workspace() {
        let mut config = Config::default();
        config
            .workspace_layouts
            .insert("0".into(), WorkspaceLayout::Tiled);
        assert!(config.validate().is_err());
    }
}
