use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum NotificationGlowStyle {
    #[default]
    CountdownDrain,
    RgbBorderMoving,
    WavyRgbMoving,
    NeonGlow,
}

impl NotificationGlowStyle {
    pub const ALL: [Self; 4] = [
        Self::CountdownDrain,
        Self::RgbBorderMoving,
        Self::WavyRgbMoving,
        Self::NeonGlow,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::CountdownDrain => "Countdown Drain (3-Sided Border)",
            Self::RgbBorderMoving => "Moving RGB Perimeter",
            Self::WavyRgbMoving => "Wavy Moving RGB Wave",
            Self::NeonGlow => "Neon Ambient Bloom",
        }
    }
}

/// A short animation the notch plays on its own every so often, not tied to
/// any notification. Everything but the glass shine runs along the rim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BorderEffect {
    #[default]
    Off,
    Rainbow,
    GlassShine,
    SweepRight,
    SweepLeft,
    SweepBounce,
    Breathe,
    Aurora,
    Comet,
    Neon,
    Heartbeat,
    Fire,
}

impl BorderEffect {
    pub const ALL: [Self; 12] = [
        Self::Off,
        Self::Rainbow,
        Self::GlassShine,
        Self::SweepRight,
        Self::SweepLeft,
        Self::SweepBounce,
        Self::Breathe,
        Self::Aurora,
        Self::Comet,
        Self::Neon,
        Self::Heartbeat,
        Self::Fire,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Rainbow => "Rainbow border",
            Self::GlassShine => "Glass reflection",
            Self::SweepRight => "Colour sweep, left to right",
            Self::SweepLeft => "Colour sweep, right to left",
            Self::SweepBounce => "Colour sweep, there and back",
            Self::Breathe => "Breathing glow",
            Self::Aurora => "Aurora",
            Self::Comet => "Comet",
            Self::Neon => "Neon sign",
            Self::Heartbeat => "Heartbeat",
            Self::Fire => "Fire",
        }
    }

    /// Whether the effect is drawn in the configured colour. Rainbow brings
    /// its own colours and the glass shine is always white.
    pub fn uses_color(self) -> bool {
        matches!(
            self,
            Self::SweepRight
                | Self::SweepLeft
                | Self::SweepBounce
                | Self::Breathe
                | Self::Comet
                | Self::Neon
                | Self::Heartbeat
        )
    }
}

/// Which state of the notch a border effect plays in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EffectScope {
    #[default]
    Always,
    /// Only on the resting pill; it fades out as the notch opens.
    CollapsedOnly,
    /// Only on the open panel.
    ExpandedOnly,
}

impl EffectScope {
    pub const ALL: [Self; 3] = [Self::Always, Self::CollapsedOnly, Self::ExpandedOnly];

    pub fn label(self) -> &'static str {
        match self {
            Self::Always => "Always",
            Self::CollapsedOnly => "Pill only",
            Self::ExpandedOnly => "Open panel only",
        }
    }

    /// How much of the effect shows at `expand` (0 shut, 1 open).
    pub fn visibility(self, expand: f32) -> f32 {
        let open = expand.clamp(0.0, 1.0);
        match self {
            Self::Always => 1.0,
            Self::CollapsedOnly => 1.0 - open,
            Self::ExpandedOnly => open,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BorderEffectConfig {
    pub effect: BorderEffect,
    /// Seconds from the end of one run to the start of the next.
    pub interval_secs: u32,
    /// How long one run lasts.
    pub duration_secs: f32,
    pub color: [f32; 4],
    /// Loop the effect without a break instead of playing it on the
    /// interval. Drawn at a capped frame rate, so it stays cheap.
    pub continuous: bool,
    /// Whether the effect plays on the resting pill, the open panel, or both.
    pub scope: EffectScope,
    /// Bumped by the settings window to play the effect once, right now.
    /// Never saved: it only has to differ from the last value the notch saw.
    #[serde(skip)]
    pub preview: u32,
}

impl BorderEffectConfig {
    pub const MIN_INTERVAL_SECS: u32 = 5;
    pub const MAX_INTERVAL_SECS: u32 = 600;
    /// Frames a second a looping effect is drawn at. Half the overlay's full
    /// rate: the motion is slow enough that the difference does not show,
    /// and it halves what a never-ending effect costs.
    pub const CONTINUOUS_FPS: f32 = 30.0;
}

impl Default for BorderEffectConfig {
    fn default() -> Self {
        Self {
            effect: BorderEffect::Off,
            interval_secs: 30,
            duration_secs: 1.8,
            color: [0.22, 0.74, 0.97, 1.0], // #38BDF8, the logo's cyan
            continuous: false,
            scope: EffectScope::Always,
            preview: 0,
        }
    }
}

/// The focus timer's lengths, in minutes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimerConfig {
    pub focus_mins: u32,
    pub short_break_mins: u32,
    pub long_break_mins: u32,
    /// Focus rounds before a long break instead of a short one.
    pub rounds: u32,
    /// Start the break as soon as a focus round ends.
    pub auto_start_breaks: bool,
}

impl Default for TimerConfig {
    fn default() -> Self {
        Self {
            focus_mins: 25,
            short_break_mins: 5,
            long_break_mins: 15,
            rounds: 4,
            auto_start_breaks: true,
        }
    }
}

/// Where the calendar slide reads events from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarConfig {
    /// An iCal (`.ics`) address — the "secret address" Google Calendar or
    /// Outlook offer for sharing — or a path to an `.ics` file.
    pub source: String,
    /// How often the feed is fetched again.
    pub refresh_mins: u32,
}

impl Default for CalendarConfig {
    fn default() -> Self {
        Self {
            source: String::new(),
            refresh_mins: 15,
        }
    }
}

/// Toasts for the charger being plugged in or out, and for a low battery.
/// Silent on a desktop: with no battery there is nothing to report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BatteryAlertConfig {
    pub enabled: bool,
    /// Warn once when the charge falls to this, and again at half of it.
    pub low_pct: u8,
}

impl Default for BatteryAlertConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            low_pct: 20,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotificationConfig {
    pub enabled: bool,
    /// Opt-in Windows toast history. This works only in an identity-enabled
    /// package after the user grants Windows notification access.
    pub windows_listener_enabled: bool,
    /// Allowed apps whose notifications will trigger the Dynamic Notch alert toast.
    pub allowed_apps: Vec<String>,
    /// How long the dynamic alert capsule dwells on screen before settling back (in seconds).
    pub toast_duration_secs: f32,
    /// Local HTTP webhook server port for receiving notifications from AI tools & scripts.
    pub webhook_port: u16,
    pub sound_enabled: bool,
    /// Glowing border style when notification alert appears.
    pub glow_style: NotificationGlowStyle,
    /// Custom RGBA colors mapped per application name.
    pub app_colors: std::collections::HashMap<String, [f32; 4]>,
}

impl Default for NotificationConfig {
    fn default() -> Self {
        let mut app_colors = std::collections::HashMap::new();
        app_colors.insert("Antigravity".to_string(), [0.0, 0.94, 1.0, 1.0]); // #00F0FF Electric Cyan
        app_colors.insert("Codex".to_string(), [0.06, 0.72, 0.51, 1.0]); // #10B981 Emerald
        app_colors.insert("Claude".to_string(), [0.98, 0.45, 0.09, 1.0]); // #EA580C Terracotta
        app_colors.insert("Cursor".to_string(), [0.39, 0.40, 0.95, 1.0]); // #6366F1 Indigo
        app_colors.insert("Terminal".to_string(), [0.66, 0.33, 0.97, 1.0]); // #A855F7 Purple
        app_colors.insert("VS Code".to_string(), [0.0, 0.47, 0.83, 1.0]); // #0078D4 VS Blue
        app_colors.insert("Slack".to_string(), [0.88, 0.12, 0.35, 1.0]); // #E01E5A Berry
        app_colors.insert("Discord".to_string(), [0.35, 0.40, 0.95, 1.0]); // #5865F2 Blurple

        Self {
            enabled: true,
            windows_listener_enabled: false,
            allowed_apps: vec![
                "Antigravity".to_string(),
                "Codex".to_string(),
                "Claude".to_string(),
                "Cursor".to_string(),
                "Terminal".to_string(),
                "VS Code".to_string(),
            ],
            toast_duration_secs: 4.5,
            webhook_port: 18923,
            sound_enabled: true,
            glow_style: NotificationGlowStyle::CountdownDrain,
            app_colors,
        }
    }
}

impl NotificationConfig {
    pub fn get_app_color(&self, app: &str) -> [f32; 4] {
        if let Some(c) = self.app_colors.get(app) {
            return *c;
        }
        for (k, v) in &self.app_colors {
            if k.eq_ignore_ascii_case(app) {
                return *v;
            }
        }
        match app.to_lowercase().as_str() {
            "antigravity" => [0.0, 0.94, 1.0, 1.0],
            "codex" => [0.06, 0.72, 0.51, 1.0],
            "claude" => [0.98, 0.45, 0.09, 1.0],
            "cursor" => [0.39, 0.40, 0.95, 1.0],
            "terminal" => [0.66, 0.33, 0.97, 1.0],
            "vs code" | "vscode" => [0.0, 0.47, 0.83, 1.0],
            "slack" => [0.88, 0.12, 0.35, 1.0],
            "discord" => [0.35, 0.40, 0.95, 1.0],
            _ => [0.22, 0.74, 0.97, 1.0],
        }
    }
}

/// One line on today's short list. Deliberately not a to-do system: this is
/// only meant to hold the handful of things today is actually about.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusItem {
    pub text: String,
    pub done: bool,
}

impl StatusItem {
    pub fn new(text: &str) -> Self {
        Self {
            text: text.to_string(),
            done: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusConfig {
    /// Small tracked label above the focus line, e.g. "TODAY".
    pub heading: String,
    /// The one thing being worked on right now. Editable inline from the notch.
    pub focus: String,
    /// Everything else today is about. Capped in the UI, not here.
    pub items: Vec<StatusItem>,
}

impl Default for StatusConfig {
    fn default() -> Self {
        Self {
            heading: "TODAY".to_string(),
            focus: "Set what you are working on".to_string(),
            items: vec![
                StatusItem::new("Ship the notch overlay"),
                StatusItem::new("Review pull requests"),
                StatusItem::new("Write the release notes"),
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WallpaperConfig {
    /// Absolute path to a PNG/JPG/BMP/GIF. Empty means "show the placeholder".
    pub path: String,
    pub caption: String,

    /// Which point of the image to keep in frame when it is cropped to the
    /// panel, as a 0..1 fraction of the image. 0.5/0.5 is dead centre.
    #[serde(default = "half")]
    pub focus_x: f32,
    #[serde(default = "half")]
    pub focus_y: f32,

    /// Extra magnification on top of the cover fit. 1.0 shows as much of the
    /// image as the panel shape allows.
    #[serde(default = "one")]
    pub zoom: f32,

    /// Panel size while the wallpaper slide is showing. Zero means "use the
    /// notch's normal expanded size"; a picture usually wants more room than a
    /// line of text does, so it gets to ask for its own.
    #[serde(default)]
    pub panel_width: u32,
    #[serde(default)]
    pub panel_height: u32,
}

fn half() -> f32 {
    0.5
}

fn one() -> f32 {
    1.0
}

impl Default for WallpaperConfig {
    fn default() -> Self {
        Self {
            path: String::new(),
            caption: String::new(),
            focus_x: 0.5,
            focus_y: 0.5,
            zoom: 1.0,
            panel_width: 0,
            panel_height: 0,
        }
    }
}

impl WallpaperConfig {
    pub fn has_image(&self) -> bool {
        !self.path.trim().is_empty()
    }

    /// Clamp the framing controls into ranges the painter can rely on.
    pub fn sanitised(&self) -> (f32, f32, f32) {
        (
            self.focus_x.clamp(0.0, 1.0),
            self.focus_y.clamp(0.0, 1.0),
            self.zoom.clamp(1.0, 4.0),
        )
    }
}

/// The Now Playing panel.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MediaConfig {
    /// Let the equaliser bars follow the sound that is actually playing.
    /// Off, they stand still. On costs a light repaint while music plays.
    pub live_wave: bool,
    /// Panel size for this slide; 0 means the centred default.
    pub panel_width: u32,
    pub panel_height: u32,
}

impl Default for MediaConfig {
    fn default() -> Self {
        Self {
            live_wave: true,
            panel_width: 0,
            panel_height: 0,
        }
    }
}

impl MediaConfig {
    /// The centred player's own size, used while the size fields are 0.
    pub const AUTO_WIDTH: f32 = 470.0;
    pub const AUTO_HEIGHT: f32 = 300.0;
}

/// Files, folders, apps and scripts pinned to the notch. Only the paths are
/// stored; nothing is copied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShelfConfig {
    pub items: Vec<String>,
    /// A folder whose newest files are shown beside the pins, such as
    /// Screenshots. Empty for none.
    pub folder: String,
    /// How many of its newest files to show.
    pub folder_count: u32,
}

impl Default for ShelfConfig {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            folder: String::new(),
            folder_count: 6,
        }
    }
}

impl ShelfConfig {
    pub const MAX_ITEMS: usize = 24;
    pub const MAX_FOLDER_COUNT: u32 = 8;

    /// Pin a path, unless it is already pinned or the shelf is full.
    /// Returns whether anything changed.
    pub fn pin(&mut self, path: &str) -> bool {
        let path = path.trim();
        if path.is_empty()
            || self.items.len() >= Self::MAX_ITEMS
            || self.items.iter().any(|p| p.eq_ignore_ascii_case(path))
        {
            return false;
        }
        self.items.push(path.to_owned());
        true
    }
}

/// Clipboard history. Off by default: what people copy includes passwords.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipboardConfig {
    pub enabled: bool,
    pub max_items: u32,
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max_items: 15,
        }
    }
}

impl ClipboardConfig {
    pub const MAX: u32 = 30;
}

/// Multi-provider AI usage polling settings (`codexbar` + webhook fallback).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UsageConfig {
    pub codexbar_enabled: bool,
    pub poll_interval_secs: u64,
    pub providers: Vec<String>,
}

impl Default for UsageConfig {
    fn default() -> Self {
        Self {
            codexbar_enabled: true,
            poll_interval_secs: 60,
            providers: vec![
                "claude".to_string(),
                "codex".to_string(),
                "antigravity".to_string(),
                "opencodego".to_string(),
            ],
        }
    }
}

impl UsageConfig {
    pub const MIN_POLL_INTERVAL_SECS: u64 = 15;
    pub const MAX_POLL_INTERVAL_SECS: u64 = 3600;

    /// Clamps user-edited values into safe operational bounds.
    pub fn clamp(&mut self) {
        self.poll_interval_secs = self.safe_poll_interval_secs();
    }

    /// Returns the poll interval bounded to `[15, 3600]` seconds.
    pub fn safe_poll_interval_secs(&self) -> u64 {
        self.poll_interval_secs
            .clamp(Self::MIN_POLL_INTERVAL_SECS, Self::MAX_POLL_INTERVAL_SECS)
    }
}

/// Third-party plugins: the master switch, the ones the user switched off,
/// and the answers they gave to each plugin's own settings.
///
/// Kept in the config rather than in the plugin's directory so uninstalling a
/// plugin never takes the user's choices with it, and so one bad plugin cannot
/// write into another's files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginConfig {
    /// Master switch. Off, no plugin is discovered or run at all.
    pub enabled: bool,
    /// Plugin ids the user switched off individually.
    pub disabled_ids: Vec<String>,
    /// `plugin id -> setting key -> value`, exactly as the plugin declared in
    /// its `settings_schema`.
    pub settings: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            disabled_ids: Vec::new(),
            settings: BTreeMap::new(),
        }
    }
}

impl PluginConfig {
    /// Whether plugins run at all and `id` in particular is switched on.
    pub fn enabled_for(&self, id: &str) -> bool {
        self.enabled && !self.disabled_ids.iter().any(|off| off == id)
    }

    /// The saved answers for `id`, empty when the user has not touched them.
    pub fn settings_for(&self, id: &str) -> BTreeMap<String, serde_json::Value> {
        self.settings.get(id).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugins_are_on_by_default_and_can_be_switched_off_individually() {
        let mut plugins = PluginConfig::default();
        assert!(plugins.enabled, "plugins ship enabled");
        assert!(plugins.disabled_ids.is_empty());
        assert!(plugins.settings.is_empty());
        assert!(plugins.enabled_for("weather"));

        plugins.disabled_ids.push("weather".to_string());
        assert!(!plugins.enabled_for("weather"));
        assert!(plugins.enabled_for("music"));

        plugins.enabled = false;
        assert!(!plugins.enabled_for("music"), "the master switch wins");
    }

    #[test]
    fn settings_are_grouped_per_plugin_and_missing_ones_are_empty() {
        let mut plugins = PluginConfig::default();
        plugins.settings.insert(
            "weather".to_string(),
            BTreeMap::from([("city".to_string(), serde_json::json!("Istanbul"))]),
        );

        assert_eq!(
            plugins.settings_for("weather").get("city"),
            Some(&serde_json::json!("Istanbul"))
        );
        assert!(plugins.settings_for("music").is_empty());

        let encoded = serde_json::to_string(&plugins).unwrap();
        let decoded: PluginConfig = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, plugins);

        // A config block written before a field existed still loads.
        let partial: PluginConfig =
            serde_json::from_str(r#"{"disabled_ids":["weather"]}"#).unwrap();
        assert!(partial.enabled, "missing `enabled` means on");
        assert!(partial.settings.is_empty());
        assert!(!partial.enabled_for("weather"));
    }
}
