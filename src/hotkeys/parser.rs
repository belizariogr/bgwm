use serde::{Deserialize, Serialize};
use std::fmt;
use thiserror::Error;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VIRTUAL_KEY, VK_ADD, VK_APPS, VK_BACK, VK_CAPITAL, VK_DELETE, VK_END, VK_F1, VK_HOME,
    VK_INSERT, VK_LWIN, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
    VK_MEDIA_STOP, VK_NEXT, VK_NUMLOCK, VK_OEM_MINUS, VK_OEM_PLUS, VK_PAUSE, VK_PRIOR, VK_SCROLL,
    VK_SNAPSHOT, VK_SUBTRACT, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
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

    /// Those of both.
    pub(super) fn with(self, other: Self) -> Self {
        Self {
            ctrl: self.ctrl || other.ctrl,
            alt: self.alt || other.alt,
            shift: self.shift || other.shift,
            win: self.win || other.win,
        }
    }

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
    /// Needed for writing and moving around, so the keyboard would be broken without it.
    pub fn is_essential(&self) -> bool {
        const KEYS: [&str; 12] = [
            "Space",
            "Enter",
            "Tab",
            "Backspace",
            "Delete",
            "Escape",
            "Left",
            "Right",
            "Up",
            "Down",
            "+",
            "-",
        ];
        let Modifiers { ctrl, alt, win, .. } = self.modifiers;
        let types = u8::try_from(self.key.0)
            .is_ok_and(|key| key.is_ascii_digit() || key.is_ascii_uppercase());
        !(ctrl || alt || win)
            && (types
                || KEYS
                    .into_iter()
                    .any(|key| token_to_vk(key) == Some(self.key)))
    }

    /// For remaps, where `Win` alone is a key like the others.
    pub fn parse_key(input: &str) -> Result<Self, HotkeyParseError> {
        if matches!(normalize_token(input.trim()), Some(ModifierToken::Win)) {
            return Ok(Self {
                modifiers: Modifiers::NONE,
                key: VK_LWIN,
                display: "Win".into(),
            });
        }
        Self::parse(input)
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
        Some(Self {
            key: number_pad_key(self.key)?,
            ..self.clone()
        })
    }

    pub fn normalize(input: &str) -> Result<String, HotkeyParseError> {
        Ok(Self::parse(input)?.display)
    }
}

pub(super) fn number_pad_key(key: VIRTUAL_KEY) -> Option<VIRTUAL_KEY> {
    match key {
        VK_OEM_PLUS => Some(VK_ADD),
        VK_OEM_MINUS => Some(VK_SUBTRACT),
        _ => None,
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

    if let Some(number) = upper.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24)
            .contains(&number)
            .then(|| VIRTUAL_KEY(VK_F1.0 + number - 1));
    }

    match upper.as_str() {
        "TAB" => Some(VIRTUAL_KEY(0x09)),
        "SPACE" => Some(VIRTUAL_KEY(0x20)),
        "ENTER" | "RETURN" => Some(VIRTUAL_KEY(0x0D)),
        "ESCAPE" | "ESC" => Some(VIRTUAL_KEY(0x1B)),
        "LEFT" => Some(VIRTUAL_KEY(0x25)),
        "RIGHT" => Some(VIRTUAL_KEY(0x27)),
        "UP" => Some(VIRTUAL_KEY(0x26)),
        "DOWN" => Some(VIRTUAL_KEY(0x28)),
        "BACKSPACE" => Some(VK_BACK),
        "INSERT" | "INS" => Some(VK_INSERT),
        "DELETE" | "DEL" => Some(VK_DELETE),
        "HOME" => Some(VK_HOME),
        "END" => Some(VK_END),
        "PAGEUP" | "PGUP" => Some(VK_PRIOR),
        "PAGEDOWN" | "PGDN" => Some(VK_NEXT),
        "CAPSLOCK" | "CAPS" => Some(VK_CAPITAL),
        "NUMLOCK" => Some(VK_NUMLOCK),
        "SCROLLLOCK" => Some(VK_SCROLL),
        "PRINTSCREEN" | "PRTSC" => Some(VK_SNAPSHOT),
        "PAUSE" => Some(VK_PAUSE),
        "MENU" => Some(VK_APPS),
        "VOLUMEUP" => Some(VK_VOLUME_UP),
        "VOLUMEDOWN" => Some(VK_VOLUME_DOWN),
        "MUTE" => Some(VK_VOLUME_MUTE),
        "PLAYPAUSE" => Some(VK_MEDIA_PLAY_PAUSE),
        "NEXTTRACK" => Some(VK_MEDIA_NEXT_TRACK),
        "PREVTRACK" => Some(VK_MEDIA_PREV_TRACK),
        "STOPTRACK" => Some(VK_MEDIA_STOP),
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
                    primary: "F1–F24",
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
                    primary: "Backspace",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Insert",
                    aliases: &["Ins"],
                },
                HotkeyHelpEntry {
                    primary: "Delete",
                    aliases: &["Del"],
                },
                HotkeyHelpEntry {
                    primary: "Home",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "End",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "PageUp",
                    aliases: &["PgUp"],
                },
                HotkeyHelpEntry {
                    primary: "PageDown",
                    aliases: &["PgDn"],
                },
                HotkeyHelpEntry {
                    primary: "CapsLock",
                    aliases: &["Caps"],
                },
                HotkeyHelpEntry {
                    primary: "NumLock",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "ScrollLock",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "PrintScreen",
                    aliases: &["PrtSc"],
                },
                HotkeyHelpEntry {
                    primary: "Pause",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Menu",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "VolumeUp",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "VolumeDown",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "Mute",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "PlayPause",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "NextTrack",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "PrevTrack",
                    aliases: &[],
                },
                HotkeyHelpEntry {
                    primary: "StopTrack",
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
            .any(|entry| entry.primary == "F1–F24"));
    }

    #[test]
    fn every_key_in_the_help_is_understood() {
        for entry in hotkey_help_sections()[2].entries {
            for key in [entry.primary].iter().chain(entry.aliases) {
                let first = key.split('–').next().unwrap();
                assert!(Hotkey::parse(first).is_ok(), "{key}");
            }
        }
        assert_eq!(Hotkey::parse("F24").unwrap().key.0, 0x87);
        assert!(Hotkey::parse("F25").is_err() && Hotkey::parse("F0").is_err());
    }

    #[test]
    fn win_alone_is_a_key_only_for_remaps() {
        assert_eq!(Hotkey::parse_key(" win ").unwrap().key, VK_LWIN);
        assert!(Hotkey::parse_key("Win+E").unwrap().modifiers.win);
        assert!(Hotkey::parse("Win").is_err() && Hotkey::parse_key("Ctrl").is_err());
    }

    #[test]
    fn rejects_empty() {
        assert_eq!(Hotkey::parse(""), Err(HotkeyParseError::Empty));
    }
}
