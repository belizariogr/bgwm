use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_ADD, VK_F1, VK_F24, VK_OEM_MINUS, VK_OEM_PLUS, VK_SUBTRACT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
    };

    pub fn from_parts(ctrl: bool, alt: bool, shift: bool, win: bool) -> Self {
        Self {
            ctrl,
            alt,
            shift,
            win,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hotkey {
    pub modifiers: Modifiers,
    #[serde(with = "vk_serde")]
    pub key: VIRTUAL_KEY,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub display: String,
}

mod vk_serde {
    use serde::{Deserialize, Deserializer, Serializer};
    use windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY;

    pub fn serialize<S>(vk: &VIRTUAL_KEY, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_u16(vk.0)
    }

    pub fn deserialize<'de, D>(deserializer: D) -> Result<VIRTUAL_KEY, D::Error>
    where
        D: Deserializer<'de>,
    {
        let code = u16::deserialize(deserializer)?;
        Ok(VIRTUAL_KEY(code))
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum HotkeyParseError {
    #[error("empty hotkey")]
    Empty,
    #[error("unknown key token: {0}")]
    UnknownToken(String),
    #[error("missing key after modifiers")]
    MissingKey,
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display)
    }
}

/// However it is written: `win+f` is the same hotkey as `Win+F`.
impl PartialEq for Hotkey {
    fn eq(&self, other: &Self) -> bool {
        self.modifiers == other.modifiers && self.key == other.key
    }
}

impl Eq for Hotkey {}

impl Hotkey {
    /// Without Win, Ctrl or Alt only function keys are not needed for writing and editing.
    pub fn types_text(&self) -> bool {
        let Modifiers { ctrl, alt, win, .. } = self.modifiers;
        !(ctrl || alt || win || (VK_F1.0..=VK_F24.0).contains(&self.key.0))
    }

    pub fn parse(input: &str) -> Result<Self, HotkeyParseError> {
        // The last `+` of `Win++` is the key.
        let input = input.trim();
        let (input, plus) = match input.strip_suffix('+') {
            Some(rest) if rest.is_empty() || rest.trim_end().ends_with('+') => (rest, Some("+")),
            _ => (input, None),
        };
        let tokens: Vec<&str> = input
            .split('+')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .chain(plus)
            .collect();
        if tokens.is_empty() {
            return Err(HotkeyParseError::Empty);
        }

        let mut modifiers = Modifiers::NONE;
        let mut key_token: Option<&str> = None;

        for token in tokens {
            match normalize_token(token) {
                Some(ModifierToken::Ctrl) => modifiers.ctrl = true,
                Some(ModifierToken::Alt) => modifiers.alt = true,
                Some(ModifierToken::Shift) => modifiers.shift = true,
                Some(ModifierToken::Win) => modifiers.win = true,
                None => {
                    if key_token.is_some() {
                        return Err(HotkeyParseError::UnknownToken(token.to_string()));
                    }
                    key_token = Some(token);
                }
            }
        }

        let key_token = key_token.ok_or(HotkeyParseError::MissingKey)?;
        let key = token_to_vk(key_token)
            .ok_or_else(|| HotkeyParseError::UnknownToken(key_token.to_string()))?;
        let display = format_hotkey(&modifiers, key_token);

        Ok(Self {
            modifiers,
            key,
            display,
        })
    }

    /// The same hotkey with the other `+` or `-` of the keyboard, in the number pad.
    pub fn on_number_pad(&self) -> Option<Self> {
        let key = match self.key {
            VK_OEM_PLUS => VK_ADD,
            VK_OEM_MINUS => VK_SUBTRACT,
            _ => return None,
        };
        Some(Self {
            key,
            ..self.clone()
        })
    }

    pub fn normalize(input: &str) -> Result<String, HotkeyParseError> {
        Ok(Self::parse(input)?.display)
    }
}

enum ModifierToken {
    Ctrl,
    Alt,
    Shift,
    Win,
}

fn normalize_token(token: &str) -> Option<ModifierToken> {
    match token.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Some(ModifierToken::Ctrl),
        "alt" => Some(ModifierToken::Alt),
        "shift" => Some(ModifierToken::Shift),
        "win" | "super" | "meta" | "windows" => Some(ModifierToken::Win),
        _ => None,
    }
}

fn token_to_vk(token: &str) -> Option<VIRTUAL_KEY> {
    let upper = token.to_ascii_uppercase();
    if upper.len() == 1 {
        let ch = upper.chars().next()?;
        if ch.is_ascii_uppercase() {
            return Some(VIRTUAL_KEY(ch as u16));
        }
        if ch.is_ascii_digit() {
            return Some(VIRTUAL_KEY(ch as u16));
        }
    }

    match upper.as_str() {
        "F1" => Some(VIRTUAL_KEY(0x70)),
        "F2" => Some(VIRTUAL_KEY(0x71)),
        "F3" => Some(VIRTUAL_KEY(0x72)),
        "F4" => Some(VIRTUAL_KEY(0x73)),
        "F5" => Some(VIRTUAL_KEY(0x74)),
        "F6" => Some(VIRTUAL_KEY(0x75)),
        "F7" => Some(VIRTUAL_KEY(0x76)),
        "F8" => Some(VIRTUAL_KEY(0x77)),
        "F9" => Some(VIRTUAL_KEY(0x78)),
        "F10" => Some(VIRTUAL_KEY(0x79)),
        "F11" => Some(VIRTUAL_KEY(0x7A)),
        "F12" => Some(VIRTUAL_KEY(0x7B)),
        "TAB" => Some(VIRTUAL_KEY(0x09)),
        "SPACE" => Some(VIRTUAL_KEY(0x20)),
        "ENTER" | "RETURN" => Some(VIRTUAL_KEY(0x0D)),
        "ESCAPE" | "ESC" => Some(VIRTUAL_KEY(0x1B)),
        "LEFT" => Some(VIRTUAL_KEY(0x25)),
        "RIGHT" => Some(VIRTUAL_KEY(0x27)),
        "UP" => Some(VIRTUAL_KEY(0x26)),
        "DOWN" => Some(VIRTUAL_KEY(0x28)),
        "+" | "PLUS" => Some(VK_OEM_PLUS),
        "-" | "MINUS" => Some(VK_OEM_MINUS),
        _ => None,
    }
}

fn format_hotkey(modifiers: &Modifiers, key_token: &str) -> String {
    let mut parts = Vec::new();
    if modifiers.ctrl {
        parts.push("Ctrl");
    }
    if modifiers.alt {
        parts.push("Alt");
    }
    if modifiers.shift {
        parts.push("Shift");
    }
    if modifiers.win {
        parts.push("Win");
    }
    parts.push(key_token);
    parts.join("+")
}

pub struct HotkeyHelpEntry {
    pub primary: &'static str,
    pub aliases: &'static [&'static str],
}

pub struct HotkeyHelpSection {
    pub title: &'static str,
    pub entries: &'static [HotkeyHelpEntry],
}

pub fn hotkey_help_sections() -> &'static [HotkeyHelpSection] {
    static SECTIONS: [HotkeyHelpSection; 3] = [
        HotkeyHelpSection {
            title: "Modifiers",
            entries: &[
                HotkeyHelpEntry {
                    primary: "Ctrl",
                    aliases: &["Control"],
                },
                HotkeyHelpEntry {
                    primary: "Alt",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Shift",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Win",
                    aliases: &["Super", "Meta", "Windows"],
                },
            ],
        },
        HotkeyHelpSection {
            title: "Keys",
            entries: &[
                HotkeyHelpEntry {
                    primary: "A–Z",
                    aliases: &["single letter"],
                },
                HotkeyHelpEntry {
                    primary: "0–9",
                    aliases: &["single digit"],
                },
            ],
        },
        HotkeyHelpSection {
            title: "Special keys",
            entries: &[
                HotkeyHelpEntry {
                    primary: "F1–F12",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Tab",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Space",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Enter",
                    aliases: &["Return"],
                },
                HotkeyHelpEntry {
                    primary: "Escape",
                    aliases: &["Esc"],
                },
                HotkeyHelpEntry {
                    primary: "Left",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Right",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Up",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Down",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "+",
                    aliases: &["Plus"],
                },
                HotkeyHelpEntry {
                    primary: "-",
                    aliases: &["Minus"],
                },
            ],
        },
    ];
    &SECTIONS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_win_number() {
        let hk = Hotkey::parse("Win+2").unwrap();
        assert!(hk.modifiers.win);
        assert_eq!(hk.key, VIRTUAL_KEY('2' as u16));
        assert_eq!(hk.display, "Win+2");
    }

    #[test]
    fn parse_win_shift_number() {
        let hk = Hotkey::parse("Win+Shift+6").unwrap();
        assert!(hk.modifiers.win);
        assert!(hk.modifiers.shift);
        assert_eq!(hk.key, VIRTUAL_KEY('6' as u16));
    }

    #[test]
    fn normalize_super_alias() {
        let hk = Hotkey::parse("Super+3").unwrap();
        assert!(hk.modifiers.win);
    }

    #[test]
    fn plus_is_a_key_and_a_separator() {
        for text in ["Win+Shift++", "win + shift + +", "Win+Shift+Plus"] {
            let hotkey = Hotkey::parse(text).unwrap();
            assert!(hotkey.modifiers.win && hotkey.modifiers.shift);
            assert_eq!(hotkey.key, VK_OEM_PLUS);
            assert_eq!(Hotkey::parse(&hotkey.display).unwrap(), hotkey);
            assert_eq!(hotkey.on_number_pad().unwrap().key, VK_ADD);
        }
        assert_eq!(Hotkey::parse("+").unwrap().key, VK_OEM_PLUS);
        assert_eq!(Hotkey::parse("Win+Shift+-").unwrap().key, VK_OEM_MINUS);
        assert_eq!(
            Hotkey::parse("Win+Shift+"),
            Err(HotkeyParseError::MissingKey)
        );
        assert!(Hotkey::parse("Win+A").unwrap().on_number_pad().is_none());
    }

    #[test]
    fn hotkey_help_lists_special_keys() {
        let sections = hotkey_help_sections();
        assert_eq!(sections.len(), 3);
        assert!(sections[2]
            .entries
            .iter()
            .any(|entry| entry.primary == "F1–F12"));
    }

    #[test]
    fn rejects_empty() {
        assert_eq!(Hotkey::parse(""), Err(HotkeyParseError::Empty));
    }
}
