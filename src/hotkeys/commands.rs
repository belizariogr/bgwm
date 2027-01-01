//! What hotkeys can do with the focused window besides moving it to a workspace.

use crate::tiling::Side;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCommand {
    ToggleFloating,
    Move(Side),
    FlipSplit,
    Grow,
    Shrink,
}

impl WindowCommand {
    /// In the order of the settings window.
    pub const ALL: [Self; 8] = [
        Self::ToggleFloating,
        Self::Move(Side::Left),
        Self::Move(Side::Right),
        Self::Move(Side::Up),
        Self::Move(Side::Down),
        Self::FlipSplit,
        Self::Grow,
        Self::Shrink,
    ];

    /// Name in the configuration file.
    pub fn key(self) -> &'static str {
        match self {
            Self::ToggleFloating => "toggle_floating",
            Self::Move(Side::Left) => "move_left",
            Self::Move(Side::Right) => "move_right",
            Self::Move(Side::Up) => "move_up",
            Self::Move(Side::Down) => "move_down",
            Self::FlipSplit => "flip_split",
            Self::Grow => "grow",
            Self::Shrink => "shrink",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ToggleFloating => "Switch between floating and tiled",
            Self::Move(Side::Left) => "Move left",
            Self::Move(Side::Right) => "Move right",
            Self::Move(Side::Up) => "Move up",
            Self::Move(Side::Down) => "Move down",
            Self::FlipSplit => "Flip side by side and stacked",
            Self::Grow => "Grow",
            Self::Shrink => "Shrink",
        }
    }

    /// See the decision about defaults in the docs before choosing a letter.
    pub fn default_hotkey(self) -> &'static str {
        match self {
            Self::ToggleFloating => "Win+Shift+F",
            Self::Move(Side::Left) => "Win+Shift+Left",
            Self::Move(Side::Right) => "Win+Shift+Right",
            Self::Move(Side::Up) => "Win+Shift+Up",
            Self::Move(Side::Down) => "Win+Shift+Down",
            Self::FlipSplit => "Win+Shift+O",
            Self::Grow => "Win+Shift++",
            Self::Shrink => "Win+Shift+-",
        }
    }
}
