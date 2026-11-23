use serde::{Deserialize, Serialize};

/// What opens the notch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum OpenWith {
    /// A click opens it and it stays open until you click elsewhere.
    Click,
    /// Resting the cursor on it opens it; leaving closes it.
    Hover,
    /// Either. A click keeps it open, a hover only while you stay.
    #[default]
    Both,
}

impl OpenWith {
    pub fn hovers(self) -> bool {
        matches!(self, OpenWith::Hover | OpenWith::Both)
    }

    pub fn clicks(self) -> bool {
        matches!(self, OpenWith::Click | OpenWith::Both)
    }
}

/// Where the scroll wheel walks through the pages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ScrollPages {
    Off,
    /// Only while the panel is open.
    OpenOnly,
    /// Over the closed pill too, which changes the face it rests on.
    #[default]
    Always,
    /// Only over the closed pill.
    ClosedOnly,
}

impl ScrollPages {
    /// From the two switches Settings shows: on the closed pill, on the open
    /// panel.
    pub fn from_parts(closed: bool, open: bool) -> Self {
        match (closed, open) {
            (true, true) => ScrollPages::Always,
            (false, true) => ScrollPages::OpenOnly,
            (true, false) => ScrollPages::ClosedOnly,
            (false, false) => ScrollPages::Off,
        }
    }

    pub fn applies(self, open: bool) -> bool {
        match self {
            ScrollPages::Off => false,
            ScrollPages::OpenOnly => open,
            ScrollPages::ClosedOnly => !open,
            ScrollPages::Always => true,
        }
    }
}

/// A mouse gesture over the notch that opens or closes it. It is read by the
/// low-level hook, so it works even while clicks pass through the notch, and
/// it is only taken while the cursor is over the notch: everywhere else the
/// button does what it always did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MouseTrigger {
    #[default]
    Off,
    MiddleClick,
    BackButton,
    ForwardButton,
    CtrlClick,
    AltClick,
    ShiftClick,
}

impl MouseTrigger {
    pub const ALL: [MouseTrigger; 7] = [
        MouseTrigger::Off,
        MouseTrigger::MiddleClick,
        MouseTrigger::BackButton,
        MouseTrigger::ForwardButton,
        MouseTrigger::CtrlClick,
        MouseTrigger::AltClick,
        MouseTrigger::ShiftClick,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MouseTrigger::Off => "None",
            MouseTrigger::MiddleClick => "Middle click",
            MouseTrigger::BackButton => "Mouse back button",
            MouseTrigger::ForwardButton => "Mouse forward button",
            MouseTrigger::CtrlClick => "Ctrl + click",
            MouseTrigger::AltClick => "Alt + click",
            MouseTrigger::ShiftClick => "Shift + click",
        }
    }

    /// The trigger needs the modifier keys held while the interface is closed.
    /// On Wayland a closed layer surface gets no keyboard focus, so those keys
    /// never arrive and this can only be a click modifier, not a trigger.
    pub fn needs_modifiers(self) -> bool {
        matches!(
            self,
            MouseTrigger::CtrlClick | MouseTrigger::AltClick | MouseTrigger::ShiftClick
        )
    }
}

/// A global keyboard shortcut. `key` is a key name as egui spells it ("N",
/// "Space", "F5", "Up"), which [`crate::notch::keys`] maps to a virtual key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hotkey {
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
    #[serde(default)]
    pub win: bool,
    pub key: String,
}

impl Hotkey {
    pub fn ctrl_alt(key: &str) -> Self {
        Self {
            ctrl: true,
            alt: true,
            shift: false,
            win: false,
            key: key.to_owned(),
        }
    }

    /// At least one modifier: a bare letter as a global shortcut would
    /// swallow that letter in every app.
    pub fn has_modifier(&self) -> bool {
        self.ctrl || self.alt || self.shift || self.win
    }

    /// "Ctrl + Alt + N".
    pub fn label(&self) -> String {
        let mut parts: Vec<&str> = Vec::with_capacity(5);
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        if self.win {
            parts.push("Win");
        }
        parts.push(&self.key);
        parts.join(" + ")
    }
}

/// How the notch is opened, closed and driven from the mouse and keyboard.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InputConfig {
    pub open_with: OpenWith,
    /// How long the cursor has to rest on the pill before hover opens it.
    /// Moving across it on the way to something else never counts.
    pub hover_delay_ms: u32,
    /// Let hover reveal the notch while it is folded away over a full-screen
    /// app, game or presentation. Off, the folded notch stays out of sight and
    /// only a click on its tab, a shortcut or the tray brings it back.
    pub hover_in_fullscreen: bool,
    /// `None` until the user picks one; see [`NotchConfig::scroll_pages`].
    pub scroll: Option<ScrollPages>,
    pub mouse_trigger: MouseTrigger,
    /// Ways the open panel closes. At least one is always on (see
    /// [`InputConfig::clean`]), or it could never close.
    pub close_on_esc: bool,
    pub close_on_outside_click: bool,
    /// Closes by itself once the cursor has left it, after the collapse delay.
    pub close_on_leave: bool,
    /// Right-click opens the notch's menu on the closed pill and on the open
    /// panel. Read by the mouse hook, so it works with click-through on.
    pub menu_on_pill: bool,
    pub menu_on_panel: bool,
    /// Open or close the notch.
    pub hotkey_toggle: Option<Hotkey>,
    /// Turn click-through on or off.
    pub hotkey_click_through: Option<Hotkey>,
    /// Stop hover from opening the notch, or let it again.
    pub hotkey_pause_hover: Option<Hotkey>,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            open_with: OpenWith::Both,
            hover_delay_ms: 200,
            // On by default: the notch folds into a tab on the screen edge
            // instead of vanishing, and the tab has to answer the cursor or
            // the only way back is a click. Users who want a silent screen
            // still turn this off, which hides the tab completely.
            hover_in_fullscreen: true,
            scroll: None,
            mouse_trigger: MouseTrigger::Off,
            close_on_esc: true,
            close_on_outside_click: true,
            close_on_leave: true,
            menu_on_pill: true,
            menu_on_panel: true,
            hotkey_toggle: Some(Hotkey::ctrl_alt("N")),
            hotkey_click_through: Some(Hotkey::ctrl_alt("C")),
            hotkey_pause_hover: None,
        }
    }
}

impl InputConfig {
    pub const MAX_HOVER_DELAY_MS: u32 = 1500;

    /// Never leave the notch with no way to close: with every close option
    /// off, a click outside comes back on.
    pub fn clean(&mut self) {
        if !self.close_on_esc && !self.close_on_outside_click && !self.close_on_leave {
            self.close_on_outside_click = true;
        }
    }

    /// Put the opening, closing, menu and wheel behaviour back to the
    /// defaults, keeping the user's shortcuts. The way out of a setup that
    /// left the notch impossible to use.
    pub fn reset_behaviour(&mut self) {
        let shortcuts = (
            self.hotkey_toggle.take(),
            self.hotkey_click_through.take(),
            self.hotkey_pause_hover.take(),
        );
        *self = Self::default();
        self.hotkey_toggle = shortcuts.0;
        self.hotkey_click_through = shortcuts.1;
        self.hotkey_pause_hover = shortcuts.2;
    }

    /// The shortcuts in a fixed order, which is also their id order when
    /// they are registered with Windows.
    pub fn hotkeys(&self) -> [Option<&Hotkey>; 3] {
        [
            self.hotkey_toggle.as_ref(),
            self.hotkey_click_through.as_ref(),
            self.hotkey_pause_hover.as_ref(),
        ]
    }
}
