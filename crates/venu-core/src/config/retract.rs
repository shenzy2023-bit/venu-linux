use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Auto-retract
// ---------------------------------------------------------------------------

/// When the notch folds itself away, and how big the tab it leaves behind is.
///
/// This is a Linux-native addition on top of the Windows port: on Wayland no
/// surface may watch the global cursor, so "fold away but stay reachable" is
/// the only honest answer to a full-screen app or a window parked on top of
/// the notch. The tab is the reachable part.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RetractConfig {
    /// Fold away while a full-screen window sits on this monitor.
    pub in_fullscreen: bool,
    /// Fold away when another window's frame comes within [`Self::margin_px`]
    /// of the notch.
    pub near_windows: bool,
    /// How close counts as near, in logical pixels. Zero means "touching".
    pub margin_px: u16,
    /// While folded, let a notification open the notch for its duration and
    /// fold it back afterwards.
    pub peek_on_toast: bool,
    /// Animate the fold. Off, the tab appears on the next frame.
    pub animate: bool,
    /// Follow the desktop's own reduce-motion setting, read once per launch
    /// and on config reload. Wayland offers no signal for changes elsewhere.
    pub follow_system_motion: bool,
    /// Width of the tab left on the screen edge.
    pub handle_width: u16,
    /// Height of the tab left on the screen edge.
    pub handle_height: u16,
}

impl RetractConfig {
    /// A window 96 px away is nowhere near the notch; past this the setting
    /// stops meaning "near" and starts swallowing the whole screen edge.
    pub const MAX_MARGIN_PX: u16 = 96;

    /// Narrower than this and the tab is hard to hit on a touchpad or at a
    /// distance, which makes the notch feel lost rather than tucked away.
    pub const MIN_HANDLE_WIDTH: u16 = 64;
    pub const MAX_HANDLE_WIDTH: u16 = 220;
    /// Four pixels is the thinnest line that still reads as "something is
    /// here" and can be hit with the cursor.
    pub const MIN_HANDLE_HEIGHT: u16 = 4;
    pub const MAX_HANDLE_HEIGHT: u16 = 12;

    /// Clamp user-edited values into the range the fold maths assumes.
    pub fn clean(&mut self) {
        self.margin_px = self.margin_px.min(Self::MAX_MARGIN_PX);
        self.handle_width = self
            .handle_width
            .clamp(Self::MIN_HANDLE_WIDTH, Self::MAX_HANDLE_WIDTH);
        self.handle_height = self
            .handle_height
            .clamp(Self::MIN_HANDLE_HEIGHT, Self::MAX_HANDLE_HEIGHT);
    }

    pub fn margin_px_f32(&self) -> f32 {
        self.margin_px as f32
    }

    /// The tab's resting size in logical pixels: `(width, height)`.
    pub fn handle_size(&self) -> (f32, f32) {
        (self.handle_width as f32, self.handle_height as f32)
    }
}

impl Default for RetractConfig {
    fn default() -> Self {
        Self {
            in_fullscreen: true,
            near_windows: true,
            // Roughly a window frame's shadow: close enough to notice a panel
            // about to be covered, far enough that a maximised app with a
            // little gutter does not fold the notch.
            margin_px: 16,
            peek_on_toast: true,
            animate: true,
            follow_system_motion: true,
            handle_width: 144,
            handle_height: 8,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::NotchConfig;

    #[test]
    fn retract_defaults_are_sane_and_clamped() {
        let cfg = RetractConfig::default();
        assert!(cfg.in_fullscreen && cfg.near_windows && cfg.peek_on_toast);
        assert!(cfg.animate && cfg.follow_system_motion);
        assert_eq!(cfg.margin_px, 16);
        // 8 px tall and 144 px wide: at 6 px the tab was invisible on the very
        // dark title bars that cause a fold (live session, round 4).
        assert_eq!(cfg.handle_size(), (144.0, 8.0));
        assert_eq!(cfg.margin_px_f32(), 16.0);

        let mut untouched = cfg.clone();
        untouched.clean();
        assert_eq!(untouched, cfg, "the defaults already sit inside the ranges");

        let mut wild = RetractConfig {
            margin_px: 999,
            handle_width: 4,
            handle_height: 99,
            ..RetractConfig::default()
        };
        wild.clean();
        assert_eq!(wild.margin_px, RetractConfig::MAX_MARGIN_PX);
        assert_eq!(wild.handle_width, RetractConfig::MIN_HANDLE_WIDTH);
        assert_eq!(wild.handle_height, RetractConfig::MAX_HANDLE_HEIGHT);

        // The other end of every range.
        let mut narrow = RetractConfig {
            margin_px: 0,
            handle_width: u16::MAX,
            handle_height: 0,
            ..RetractConfig::default()
        };
        narrow.clean();
        assert_eq!(narrow.margin_px, 0, "zero margin means touching");
        assert_eq!(narrow.handle_width, RetractConfig::MAX_HANDLE_WIDTH);
        assert_eq!(narrow.handle_height, RetractConfig::MIN_HANDLE_HEIGHT);

        // The notch's own clean() reaches it.
        let mut notch = NotchConfig {
            retract: RetractConfig {
                margin_px: 500,
                ..RetractConfig::default()
            },
            ..NotchConfig::default()
        };
        notch.clamp();
        assert_eq!(notch.retract.margin_px, RetractConfig::MAX_MARGIN_PX);
    }

    #[test]
    fn a_config_without_the_retract_section_loads_with_defaults() {
        // A config written before auto-retract existed: no `retract` key.
        let mut value = serde_json::to_value(NotchConfig::default()).unwrap();
        assert!(
            value.as_object_mut().unwrap().remove("retract").is_some(),
            "the section is serialised"
        );
        let old: NotchConfig = serde_json::from_value(value).unwrap();
        assert_eq!(old.retract, RetractConfig::default());
        assert!(old.retract.in_fullscreen, "an upgrade never folds less");

        // And it round-trips once written.
        let text = serde_json::to_string(&old).unwrap();
        let back: NotchConfig = serde_json::from_str(&text).unwrap();
        assert_eq!(back.retract, old.retract);
    }
}
