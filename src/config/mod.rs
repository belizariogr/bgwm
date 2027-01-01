mod schema;

pub use schema::{
    is_executable_full_path, matches_executable, ActiveWindowSettings, AppRule, Config,
    ConfigError, KeyRemap, SettingsWindow, StartupSettings, TilingSpacing, WorkspaceLayout,
};

use std::fs;
use std::path::{Path, PathBuf};

const CONFIG_FILE: &str = "config.json";
/// Written by the main process and shown by the settings process.
const UNAVAILABLE_HOTKEYS_FILE: &str = "unavailable_hotkeys.json";

pub fn config_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".config")
        .join("bgwm")
}

pub fn config_path() -> PathBuf {
    config_dir().join(CONFIG_FILE)
}

pub fn load() -> Result<Config, ConfigError> {
    let path = config_path();
    if !path.exists() {
        let config = Config::default();
        save(&config)?;
        return Ok(config);
    }
    let data = fs::read_to_string(&path).map_err(|e| ConfigError::Io {
        path: path.clone(),
        source: e,
    })?;
    let mut config: Config = serde_json::from_str(&data)?;
    config.add_missing_window_hotkeys();
    config.validate()?;
    Ok(config)
}

pub fn save(config: &Config) -> Result<(), ConfigError> {
    config.validate()?;
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| ConfigError::Io {
            path: parent.to_path_buf(),
            source: e,
        })?;
    }
    let data = serde_json::to_string_pretty(config)?;
    fs::write(&path, data).map_err(|e| ConfigError::Io {
        path: path.clone(),
        source: e,
    })?;
    Ok(())
}

pub fn save_unavailable_hotkeys(hotkeys: &[String]) -> Result<(), ConfigError> {
    let path = config_dir().join(UNAVAILABLE_HOTKEYS_FILE);
    let data = serde_json::to_string(hotkeys)?;
    fs::write(&path, data).map_err(|source| ConfigError::Io { path, source })
}

/// Hotkeys that are configured but owned by another program.
pub fn load_unavailable_hotkeys() -> Vec<String> {
    fs::read_to_string(config_dir().join(UNAVAILABLE_HOTKEYS_FILE))
        .ok()
        .and_then(|data| serde_json::from_str(&data).ok())
        .unwrap_or_default()
}

pub fn load_from_path(path: &Path) -> Result<Config, ConfigError> {
    let data = fs::read_to_string(path).map_err(|e| ConfigError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    let mut config: Config = serde_json::from_str(&data)?;
    config.add_missing_window_hotkeys();
    config.validate()?;
    Ok(config)
}

pub fn save_to_path(config: &Config, path: &Path) -> Result<(), ConfigError> {
    config.validate()?;
    let data = serde_json::to_string_pretty(config)?;
    fs::write(path, data).map_err(|e| ConfigError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    Ok(())
}
