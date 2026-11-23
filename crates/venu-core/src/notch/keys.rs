//! Global shortcut plumbing that touches no OS: key names to virtual key codes
//! and modifier flags for `RegisterHotKey` (Windows), and to XKB keysym names
//! and modifier names for the `GlobalShortcuts` portal (Linux). Kept pure so
//! it can be tested on any platform.

use std::sync::atomic::{AtomicU8, Ordering};

use crate::config::Hotkey;

/// What became of a shortcut when the notch registered it, for Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyStatus {
    /// Not set, or not registered yet.
    Off,
    Active,
    /// Windows refused it, nearly always because another app owns it.
    InUse,
}

static STATUS: [AtomicU8; 3] = [AtomicU8::new(0), AtomicU8::new(0), AtomicU8::new(0)];

pub fn set_status(index: usize, status: HotkeyStatus) {
    if let Some(slot) = STATUS.get(index) {
        let code = match status {
            HotkeyStatus::Off => 0,
            HotkeyStatus::Active => 1,
            HotkeyStatus::InUse => 2,
        };
        slot.store(code, Ordering::Release);
    }
}

/// The shortcut at `index`, in [`crate::config::InputConfig::hotkeys`] order.
pub fn status(index: usize) -> HotkeyStatus {
    match STATUS.get(index).map(|s| s.load(Ordering::Acquire)) {
        Some(1) => HotkeyStatus::Active,
        Some(2) => HotkeyStatus::InUse,
        _ => HotkeyStatus::Off,
    }
}

/// A key, named independently of any toolkit.
///
/// Windows turns it into a virtual key code for `RegisterHotKey`; Linux turns
/// it into an XKB keysym name for the GlobalShortcuts portal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A letter, digit or punctuation key, upper-cased.
    Char(char),
    /// `F1`..=`F24`.
    F(u8),
    Escape,
    Tab,
    Space,
    Enter,
    Backspace,
    Insert,
    Delete,
    Home,
    End,
    PageUp,
    PageDown,
    Left,
    Up,
    Right,
    Down,
}

impl Key {
    /// Parses a key named the way the Settings recorder and egui name it:
    /// `N`, `7`, `F5`, `Space`, `Left`, `Semicolon`.
    pub fn parse(name: &str) -> Option<Key> {
        let name = name.trim();
        if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u8>().ok()) {
            return (1..=24).contains(&n).then_some(Key::F(n));
        }
        let mut chars = name.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_alphanumeric() {
                return Some(Key::Char(c.to_ascii_uppercase()));
            }
        }
        let key = match name {
            "Space" => Key::Space,
            "Enter" => Key::Enter,
            "Tab" => Key::Tab,
            "Backspace" => Key::Backspace,
            "Escape" => Key::Escape,
            "Insert" => Key::Insert,
            "Delete" => Key::Delete,
            "Home" => Key::Home,
            "End" => Key::End,
            "PageUp" => Key::PageUp,
            "PageDown" => Key::PageDown,
            "Left" => Key::Left,
            "Up" => Key::Up,
            "Right" => Key::Right,
            "Down" => Key::Down,
            "Semicolon" => Key::Char(';'),
            "Equals" => Key::Char('='),
            "Plus" => Key::Char('+'),
            "Comma" => Key::Char(','),
            "Minus" => Key::Char('-'),
            "Period" => Key::Char('.'),
            "Slash" => Key::Char('/'),
            "Questionmark" => Key::Char('?'),
            "Backtick" => Key::Char('`'),
            "OpenBracket" => Key::Char('['),
            "Backslash" => Key::Char('\\'),
            "CloseBracket" => Key::Char(']'),
            "Quote" => Key::Char('\''),
            "Colon" => Key::Char(':'),
            "Pipe" => Key::Char('|'),
            _ => return None,
        };
        Some(key)
    }

    /// The XKB keysym name the portal expects in a `preferred_trigger`:
    /// `n`, `F5`, `space`, `Page_Up`.
    pub fn keysym(self) -> String {
        match self {
            Key::Char(c) => char_keysym(c),
            Key::F(n) => format!("F{n}"),
            Key::Escape => "Escape".to_owned(),
            Key::Tab => "Tab".to_owned(),
            Key::Space => "space".to_owned(),
            Key::Enter => "Return".to_owned(),
            Key::Backspace => "BackSpace".to_owned(),
            Key::Insert => "Insert".to_owned(),
            Key::Delete => "Delete".to_owned(),
            Key::Home => "Home".to_owned(),
            Key::End => "End".to_owned(),
            Key::PageUp => "Page_Up".to_owned(),
            Key::PageDown => "Page_Down".to_owned(),
            Key::Left => "Left".to_owned(),
            Key::Up => "Up".to_owned(),
            Key::Right => "Right".to_owned(),
            Key::Down => "Down".to_owned(),
        }
    }
}

fn char_keysym(c: char) -> String {
    let name = match c {
        ';' => "semicolon",
        '=' => "equal",
        '+' => "plus",
        ',' => "comma",
        '-' => "minus",
        '.' => "period",
        '/' => "slash",
        '?' => "question",
        '`' => "grave",
        '[' => "bracketleft",
        '\\' => "backslash",
        ']' => "bracketright",
        '\'' => "apostrophe",
        ':' => "colon",
        '|' => "bar",
        other => return other.to_ascii_lowercase().to_string(),
    };
    name.to_owned()
}

/// The four modifiers the GlobalShortcuts portal understands. Super, Meta and
/// Win are the same key, which the portal spells `LOGO`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LinuxModifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub logo: bool,
}

impl LinuxModifiers {
    pub fn from_hotkey(hotkey: &Hotkey) -> Self {
        Self {
            ctrl: hotkey.ctrl,
            alt: hotkey.alt,
            shift: hotkey.shift,
            logo: hotkey.win,
        }
    }

    pub fn is_empty(&self) -> bool {
        !(self.ctrl || self.alt || self.shift || self.logo)
    }

    /// `CTRL+ALT+n`: the portal's `preferred_trigger` syntax.
    pub fn trigger(&self, key: Key) -> String {
        let keysym = key.keysym();
        let mut parts: Vec<&str> = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("CTRL");
        }
        if self.alt {
            parts.push("ALT");
        }
        if self.shift {
            parts.push("SHIFT");
        }
        if self.logo {
            parts.push("LOGO");
        }
        parts.push(keysym.as_str());
        parts.join("+")
    }
}

/// `(modifiers, key)` for the GlobalShortcuts portal, or `None` when the
/// shortcut has no modifier or names a key Linux cannot bind. A shortcut
/// without a modifier would swallow that key in every app, so it is refused
/// here just as on Windows.
pub fn linux_registration(hotkey: &Hotkey) -> Option<(LinuxModifiers, Key)> {
    let key = Key::parse(&hotkey.key)?;
    let modifiers = LinuxModifiers::from_hotkey(hotkey);
    if modifiers.is_empty() {
        return None;
    }
    Some((modifiers, key))
}

/// The portal `preferred_trigger` string for a shortcut, e.g. `CTRL+ALT+n`.
/// Also what Settings validates a recorded shortcut with on Linux.
pub fn portal_trigger(hotkey: &Hotkey) -> Option<String> {
    linux_registration(hotkey).map(|(modifiers, key)| modifiers.trigger(key))
}

/// `RegisterHotKey` modifier flags.
const MOD_ALT: u32 = 0x0001;
const MOD_CONTROL: u32 = 0x0002;
const MOD_SHIFT: u32 = 0x0004;
const MOD_WIN: u32 = 0x0008;
/// Holding the keys down fires once, not on every auto-repeat.
const MOD_NOREPEAT: u32 = 0x4000;

/// Virtual key code for a key named the way egui names it, or `None` for a
/// key that cannot be a global shortcut here.
pub fn vk_for(name: &str) -> Option<u32> {
    let bytes = name.as_bytes();
    if bytes.len() == 1 {
        let c = bytes[0].to_ascii_uppercase();
        // Letters and digits are their own ASCII codes as virtual keys.
        if c.is_ascii_uppercase() || c.is_ascii_digit() {
            return Some(c as u32);
        }
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    let vk = match name {
        "Space" => 0x20,
        "Enter" => 0x0D,
        "Tab" => 0x09,
        "Backspace" => 0x08,
        "Escape" => 0x1B,
        "Insert" => 0x2D,
        "Delete" => 0x2E,
        "Home" => 0x24,
        "End" => 0x23,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "Left" => 0x25,
        "Up" => 0x26,
        "Right" => 0x27,
        "Down" => 0x28,
        "Semicolon" => 0xBA,
        "Equals" | "Plus" => 0xBB,
        "Comma" => 0xBC,
        "Minus" => 0xBD,
        "Period" => 0xBE,
        "Slash" | "Questionmark" => 0xBF,
        "Backtick" => 0xC0,
        "OpenBracket" => 0xDB,
        "Backslash" | "Pipe" => 0xDC,
        "CloseBracket" => 0xDD,
        "Quote" => 0xDE,
        _ => return None,
    };
    Some(vk)
}

/// `(modifiers, virtual key)` for `RegisterHotKey`, or `None` when the
/// shortcut has no modifier or names an unknown key.
pub fn registration(hotkey: &Hotkey) -> Option<(u32, u32)> {
    if !hotkey.has_modifier() {
        return None;
    }
    let vk = vk_for(&hotkey.key)?;
    let mut mods = MOD_NOREPEAT;
    if hotkey.ctrl {
        mods |= MOD_CONTROL;
    }
    if hotkey.alt {
        mods |= MOD_ALT;
    }
    if hotkey.shift {
        mods |= MOD_SHIFT;
    }
    if hotkey.win {
        mods |= MOD_WIN;
    }
    Some((mods, vk))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_digits_and_function_keys_map_to_their_codes() {
        assert_eq!(vk_for("N"), Some(0x4E));
        assert_eq!(vk_for("n"), Some(0x4E));
        assert_eq!(vk_for("7"), Some(0x37));
        assert_eq!(vk_for("F1"), Some(0x70));
        assert_eq!(vk_for("F24"), Some(0x87));
        assert_eq!(vk_for("F25"), None);
        assert_eq!(vk_for("Space"), Some(0x20));
        assert_eq!(vk_for("Copy"), None);
    }

    #[test]
    fn a_shortcut_needs_a_modifier_and_a_known_key() {
        let ctrl_alt_n = Hotkey::ctrl_alt("N");
        assert_eq!(
            registration(&ctrl_alt_n),
            Some((MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x4E))
        );
        let bare = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: "N".into(),
        };
        assert_eq!(registration(&bare), None);
        assert_eq!(registration(&Hotkey::ctrl_alt("Paste")), None);
        assert_eq!(ctrl_alt_n.label(), "Ctrl + Alt + N");
    }

    #[test]
    fn parses_linux_keys_and_their_keysym_names() {
        assert_eq!(Key::parse("N"), Some(Key::Char('N')));
        assert_eq!(Key::parse("n"), Some(Key::Char('N')));
        assert_eq!(Key::parse("n").map(Key::keysym).as_deref(), Some("n"));
        assert_eq!(Key::parse("C").map(Key::keysym).as_deref(), Some("c"));
        assert_eq!(Key::parse("7").map(Key::keysym).as_deref(), Some("7"));
        assert_eq!(Key::parse("F5"), Some(Key::F(5)));
        assert_eq!(Key::parse("F5").map(Key::keysym).as_deref(), Some("F5"));
        assert_eq!(Key::parse("F25"), None);
        assert_eq!(Key::parse("F0"), None);
        assert_eq!(Key::parse("Left").map(Key::keysym).as_deref(), Some("Left"));
        assert_eq!(
            Key::parse("PageUp").map(Key::keysym).as_deref(),
            Some("Page_Up")
        );
        assert_eq!(
            Key::parse("Space").map(Key::keysym).as_deref(),
            Some("space")
        );
        assert_eq!(
            Key::parse("Semicolon").map(Key::keysym).as_deref(),
            Some("semicolon")
        );
        assert_eq!(Key::parse("Copy"), None);
    }

    #[test]
    fn linux_accepts_super_and_the_usual_keys() {
        let super_k = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: true,
            key: "K".to_owned(),
        };
        assert_eq!(
            linux_registration(&super_k).map(|(m, _)| m.logo),
            Some(true)
        );
        assert_eq!(portal_trigger(&super_k).as_deref(), Some("LOGO+k"));

        let ctrl_alt_n = Hotkey::ctrl_alt("N");
        assert_eq!(portal_trigger(&ctrl_alt_n).as_deref(), Some("CTRL+ALT+n"));

        let super_shift_f5 = Hotkey {
            ctrl: false,
            alt: false,
            shift: true,
            win: true,
            key: "F5".to_owned(),
        };
        assert_eq!(
            portal_trigger(&super_shift_f5).as_deref(),
            Some("SHIFT+LOGO+F5")
        );

        // Bare keys, and keys Linux has no keysym for, are refused.
        let bare = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
            key: "N".to_owned(),
        };
        assert_eq!(linux_registration(&bare), None);
        assert_eq!(portal_trigger(&Hotkey::ctrl_alt("Paste")), None);
    }
}
