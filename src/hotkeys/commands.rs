//! What hotkeys can do with the focused window besides moving it to a workspace.

use crate::tiling::Side;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCommand {
    Close,
    ToggleFloating,
    /// Gives the focus to the next window on that side.
    Focus(Side),
    Move(Side),
    FlipSplit,
    Grow,
    Shrink,
}

impl WindowCommand {
    /// In the order of the settings window.
    pub const ALL: [Self; 13] = [
        Self::Close,
        Self::ToggleFloating,
        Self::Focus(Side::Left),
        Self::Focus(Side::Right),
        Self::Focus(Side::Up),
        Self::Focus(Side::Down),
        Self::Move(Side::Left),
        Self::Move(Side::Right),
        Self::Move(Side::Up),
        Self::Move(Side::Down),
        Self::FlipSplit,
        Self::Grow,
        Self::Shrink,
    ];

    /// The others do nothing in floating workspaces.
    pub fn works_without_tiles(self) -> bool {
        self == Self::Close
    }

    /// Name in the configuration file.
    pub fn key(self) -> &'static str {
        match self {
            Self::Close => "close",
            Self::ToggleFloating => "toggle_floating",
            Self::Focus(Side::Left) => "focus_left",
            Self::Focus(Side::Right) => "focus_right",
            Self::Focus(Side::Up) => "focus_up",
            Self::Focus(Side::Down) => "focus_down",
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
            Self::Close => "Close window",
            Self::ToggleFloating => "Switch between floating and tiled",
            Self::Focus(Side::Left) => "Select window to the left",
            Self::Focus(Side::Right) => "Select window to the right",
            Self::Focus(Side::Up) => "Select window above",
            Self::Focus(Side::Down) => "Select window below",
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
            Self::Close => "Win+W",
            Self::ToggleFloating => "Win+Shift+F",
            Self::Focus(Side::Left) => "Win+Left",
            Self::Focus(Side::Right) => "Win+Right",
            Self::Focus(Side::Up) => "Win+Up",
            Self::Focus(Side::Down) => "Win+Down",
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
