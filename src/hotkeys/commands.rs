//! What hotkeys can do with the focused window besides moving it to a workspace.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCommand {
    ToggleFloating,
}

impl WindowCommand {
    /// In the order of the settings window.
    pub const ALL: [Self; 1] = [Self::ToggleFloating];

    /// Name in the configuration file.
    pub fn key(self) -> &'static str {
        match self {
            Self::ToggleFloating => "toggle_floating",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ToggleFloating => "Switch between floating and tiled",
        }
    }

    pub fn default_hotkey(self) -> &'static str {
        match self {
            Self::ToggleFloating => "Win+Shift+F",
        }
    }
}
