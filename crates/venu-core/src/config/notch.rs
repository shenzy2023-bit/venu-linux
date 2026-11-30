use serde::{Deserialize, Serialize};

use super::{
    BatteryAlertConfig, BorderEffectConfig, CalendarConfig, ClipboardConfig, InputConfig,
    MediaConfig, NotificationConfig, RetractConfig, ScrollPages, ShelfConfig, TimerConfig,
    UsageConfig,
};
use crate::plugin::PluginId;

// ---------------------------------------------------------------------------
// Notch
// ---------------------------------------------------------------------------

/// Horizontal anchor for the notch on its monitor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotchAlign {
    Left,
    Center,
    Right,
}

fn default_theme() -> NotchTheme {
    NotchTheme::Dark
}

/// How the notch is finished.
///
/// This is a surface treatment, not a full re-skin: the accent stays yours and
/// the layout never changes. Only the panel and the type tones move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotchTheme {
    /// Near-black obsidian. The default, and the only one that truly vanishes
    /// into a laptop bezel.
    Dark,
    /// Bone-white panel with dark type, for light desktops.
    Light,
    /// Translucent frosted glass, with the screen behind it blurred through the panel.
    Frosted,
    /// Pure clear see-through glass without backdrop blur.
    Transparent,
    /// Deep soft-diffusion blur with smooth ambient background colors.
    Blurred,
    /// Windows Fluent Acrylic style with rich ambient tint and balanced diffusion.
    Acrylic,
}

impl NotchTheme {
    pub const ALL: [NotchTheme; 6] = [
        NotchTheme::Dark,
        NotchTheme::Light,
        NotchTheme::Frosted,
        NotchTheme::Transparent,
        NotchTheme::Blurred,
        NotchTheme::Acrylic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            NotchTheme::Dark => "Dark",
            NotchTheme::Light => "Light",
            NotchTheme::Frosted => "Frosted",
            NotchTheme::Transparent => "Transparent",
            NotchTheme::Blurred => "Blurred",
            NotchTheme::Acrylic => "Acrylic",
        }
    }

    /// The panel colour this theme wants. Applied when the user switches
    /// themes; they are free to tint it afterwards.
    pub fn default_surface(self) -> [f32; 4] {
        match self {
            NotchTheme::Dark => [0.031, 0.031, 0.043, 0.97],
            NotchTheme::Light => [0.965, 0.965, 0.976, 0.97],
            // Low alpha on purpose: the blurred capture behind it supplies
            // most of the body, and this is only the tint on top.
            NotchTheme::Frosted => [0.07, 0.07, 0.09, 0.55],
            NotchTheme::Transparent => [0.04, 0.04, 0.06, 0.28],
            NotchTheme::Blurred => [0.06, 0.06, 0.08, 0.60],
            NotchTheme::Acrylic => [0.09, 0.09, 0.13, 0.70],
        }
    }
}

/// How the settings window itself looks and sits. Nothing to do with the
/// overlays — this is only the chrome around the controls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SettingsWindowConfig {
    /// How frosted the glass is, 0 to 1. Low lets the blurred desktop show
    /// through; high is close to a solid panel. Windows sets the blur itself.
    pub glass: f32,
    /// Keep the window above others, like a floating palette.
    pub pinned: bool,
    /// The one saturated colour in the window: switches, tabs, the selected
    /// page, slider fills.
    pub accent: [f32; 4],
}

impl SettingsWindowConfig {
    /// Below this, light text over a bright desktop stops being legible.
    pub const MIN_GLASS: f32 = 0.15;
}

impl Default for SettingsWindowConfig {
    fn default() -> Self {
        Self {
            glass: 0.6,
            pinned: true,
            accent: [0.463, 0.580, 0.980, 1.0],
        }
    }
}

/// The faces the notch can show. The order of [`NotchConfig::slides`] is the
/// carousel order the scroll wheel walks through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SlideKind {
    /// Split view: what today is about (left) and today's short list (right).
    Status,
    /// Oversized clock plus the date.
    Clock,
    /// The classic scrolling marquee, now living inside the notch.
    Marquee,
    /// A picture you want to be reminded of, with an optional caption.
    Wallpaper,
    /// Whatever is currently playing in the system's media session, if
    /// anything: title, artist, art, and transport controls.
    Media,
    /// Notification Center: alerts, task updates, and messages from allowed apps.
    Notifications,
    /// Claude Code usage: context window, session cost, and rate limits.
    Usage,
    /// Live Windows system resource usage and power state.
    Stats,
    /// A Pomodoro focus timer with breaks.
    Timer,
    /// What is on your calendar next, from an iCal feed.
    Calendar,
    /// One-click switches: microphone, sound, dark mode, keep awake.
    Controls,
    /// Pinned files, folders, apps and scripts, plus the newest files of one
    /// folder. Venu stores paths only, never copies.
    Shelf,
    /// Recently copied text, one click to copy it again. Opt-in, memory only.
    Clipboard,
}

impl SlideKind {
    pub const ALL: [SlideKind; 13] = [
        SlideKind::Status,
        SlideKind::Clock,
        SlideKind::Marquee,
        SlideKind::Wallpaper,
        SlideKind::Media,
        SlideKind::Notifications,
        SlideKind::Usage,
        SlideKind::Stats,
        SlideKind::Timer,
        SlideKind::Calendar,
        SlideKind::Controls,
        SlideKind::Shelf,
        SlideKind::Clipboard,
    ];

    /// The deck a fresh install starts with: everything except clipboard
    /// history, which is opt-in and would only say "turned off" until then.
    pub fn default_deck() -> Vec<SlideKind> {
        Self::ALL
            .into_iter()
            .filter(|kind| *kind != SlideKind::Clipboard)
            .collect()
    }

    pub fn label(self) -> &'static str {
        self.label_for(crate::i18n::Language::En)
    }

    /// Returns the localized slide name for `lang`.
    pub const fn label_for(self, lang: crate::i18n::Language) -> &'static str {
        use crate::i18n::Language;
        match (lang, self) {
            (Language::En, SlideKind::Status) => "Status",
            (Language::En, SlideKind::Clock) => "Clock",
            (Language::En, SlideKind::Marquee) => "Moving text",
            (Language::En, SlideKind::Wallpaper) => "Wallpaper",
            (Language::En, SlideKind::Media) => "Now Playing",
            (Language::En, SlideKind::Notifications) => "Notifications",
            (Language::En, SlideKind::Usage) => "AI Usage",
            (Language::En, SlideKind::Stats) => "Stats",
            (Language::En, SlideKind::Timer) => "Focus Timer",
            (Language::En, SlideKind::Calendar) => "Calendar",
            (Language::En, SlideKind::Controls) => "Quick Toggles",
            (Language::En, SlideKind::Shelf) => "Shelf",
            (Language::En, SlideKind::Clipboard) => "Clipboard",
            (Language::Tr, SlideKind::Status) => "Durum",
            (Language::Tr, SlideKind::Clock) => "Saat",
            (Language::Tr, SlideKind::Marquee) => "Kayan Yaz\u{0131}",
            (Language::Tr, SlideKind::Wallpaper) => "Duvar Ka\u{011f}\u{0131}d\u{0131}",
            (Language::Tr, SlideKind::Media) => "\u{015e}imdi \u{00c7}al\u{0131}yor",
            (Language::Tr, SlideKind::Notifications) => "Bildirimler",
            (Language::Tr, SlideKind::Usage) => "AI Kullan\u{0131}m\u{0131}",
            (Language::Tr, SlideKind::Stats) => "\u{0130}statistikler",
            (Language::Tr, SlideKind::Timer) => "Odak Zamanlay\u{0131}c\u{0131}",
            (Language::Tr, SlideKind::Calendar) => "Takvim",
            (Language::Tr, SlideKind::Controls) => "H\u{0131}zl\u{0131} Anahtarlar",
            (Language::Tr, SlideKind::Shelf) => "Raf",
            (Language::Tr, SlideKind::Clipboard) => "Pano",
        }
    }
}

/// A face in the notch's deck: one of Venu's own slides, or one a plugin
/// contributes.
///
/// Serialised as the slide's own name (`"Clock"`) for built-ins, so configs
/// written before plugins existed keep loading unchanged, and as
/// `"plugin:<id>"` for plugin faces.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SlideId {
    Builtin(SlideKind),
    Plugin(PluginId),
}

impl SlideId {
    /// Prefix that marks a plugin's own face.
    pub const PLUGIN_PREFIX: &'static str = "plugin:";

    pub fn builtin(kind: SlideKind) -> Self {
        Self::Builtin(kind)
    }

    pub fn plugin(id: PluginId) -> Self {
        Self::Plugin(id)
    }

    /// The built-in slide, when this is one.
    pub fn as_builtin(&self) -> Option<SlideKind> {
        match self {
            Self::Builtin(kind) => Some(*kind),
            Self::Plugin(_) => None,
        }
    }

    /// The plugin id, when this is a plugin's face.
    pub fn plugin_id(&self) -> Option<&PluginId> {
        match self {
            Self::Plugin(id) => Some(id),
            Self::Builtin(_) => None,
        }
    }

    pub fn is_plugin(&self) -> bool {
        matches!(self, Self::Plugin(_))
    }
}

impl From<SlideKind> for SlideId {
    fn from(kind: SlideKind) -> Self {
        Self::Builtin(kind)
    }
}

impl From<PluginId> for SlideId {
    fn from(id: PluginId) -> Self {
        Self::Plugin(id)
    }
}

impl Serialize for SlideId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Builtin(kind) => kind.serialize(serializer),
            Self::Plugin(id) => serializer.serialize_str(&format!("{}{id}", Self::PLUGIN_PREFIX)),
        }
    }
}

impl<'de> Deserialize<'de> for SlideId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        if let Some(rest) = raw.strip_prefix(Self::PLUGIN_PREFIX) {
            let id = PluginId::parse(rest).map_err(serde::de::Error::custom)?;
            return Ok(Self::Plugin(id));
        }
        // Built-ins keep the spelling `SlideKind` has always serialised to.
        let kind = SlideKind::deserialize(serde::de::value::StrDeserializer::<D::Error>::new(
            raw.as_str(),
        ))?;
        Ok(Self::Builtin(kind))
    }
}

/// Default face the notch shows when collapsed and resting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CollapsedMode {
    /// Stays on whichever slide was last viewed in the carousel.
    #[default]
    LastActive,
    /// Resets to Status slide.
    Status,
    /// Resets to Clock / Time slide.
    Clock,
    /// Resets to Moving Text marquee.
    Marquee,
    /// Resets to Wallpaper picture slide.
    Wallpaper,
    /// Resets to Now Playing media slide.
    Media,
    /// Resets to Notifications unread indicator.
    Notifications,
    /// Resets to Claude Code usage slide.
    Usage,
    /// Resets to system stats slide.
    Stats,
    /// Resets to the focus timer.
    Timer,
    /// Resets to the calendar slide.
    Calendar,
    /// Smart / Auto mode: shows active alerts if unread, or Now Playing if music is on, otherwise Clock.
    Auto,
}

impl CollapsedMode {
    pub const ALL: [CollapsedMode; 12] = [
        CollapsedMode::LastActive,
        CollapsedMode::Status,
        CollapsedMode::Clock,
        CollapsedMode::Marquee,
        CollapsedMode::Wallpaper,
        CollapsedMode::Media,
        CollapsedMode::Notifications,
        CollapsedMode::Usage,
        CollapsedMode::Stats,
        CollapsedMode::Timer,
        CollapsedMode::Calendar,
        CollapsedMode::Auto,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CollapsedMode::LastActive => "Last Active",
            CollapsedMode::Status => "Status",
            CollapsedMode::Clock => "Clock",
            CollapsedMode::Marquee => "Moving text",
            CollapsedMode::Wallpaper => "Wallpaper",
            CollapsedMode::Media => "Now Playing",
            CollapsedMode::Notifications => "Notifications",
            CollapsedMode::Usage => "Claude Usage",
            CollapsedMode::Stats => "Stats",
            CollapsedMode::Timer => "Focus Timer",
            CollapsedMode::Calendar => "Calendar",
            CollapsedMode::Auto => "Dynamic / Auto",
        }
    }
}

/// A starting point for [`ShapeConfig`]. Picking one fills in the numbers;
/// touching any slider afterwards turns it into [`ShapePreset::Custom`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ShapePreset {
    /// The original Venu silhouette.
    #[default]
    Classic,
    /// Fully round ends with small shoulders — the phone-island look.
    Pill,
    /// Gentle corners and wide, melting shoulders.
    Soft,
    /// Tight corners and barely-there shoulders, for a crisp, technical look.
    Sharp,
    /// Hand-tuned values.
    Custom,
}

impl ShapePreset {
    /// The presets offered as one-click starting points (not `Custom`).
    pub const PICKS: [ShapePreset; 4] = [
        ShapePreset::Classic,
        ShapePreset::Pill,
        ShapePreset::Soft,
        ShapePreset::Sharp,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ShapePreset::Classic => "Classic",
            ShapePreset::Pill => "Pill",
            ShapePreset::Soft => "Soft",
            ShapePreset::Sharp => "Sharp",
            ShapePreset::Custom => "Custom",
        }
    }

    /// `(pill corners, panel corners, pill shoulders, panel shoulders)`, or
    /// `None` for `Custom`, which keeps whatever is set.
    pub fn geometry(self) -> Option<(f32, f32, f32, f32)> {
        match self {
            ShapePreset::Classic => Some((20.0, 26.0, 16.0, 24.0)),
            ShapePreset::Pill => Some((ShapeConfig::MAX_RADIUS, 34.0, 9.0, 14.0)),
            ShapePreset::Soft => Some((14.0, 20.0, 22.0, 32.0)),
            ShapePreset::Sharp => Some((6.0, 10.0, 4.0, 6.0)),
            ShapePreset::Custom => None,
        }
    }
}

/// How the notch's silhouette and finish are drawn.
///
/// Every number here feeds the same outline the painter fills, the window
/// hit-tests and the border effects trace (`notch/geom.rs`), so changing it
/// changes all three together. The defaults are the original constants, so a
/// config written before this existed looks exactly as it did.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShapeConfig {
    pub preset: ShapePreset,
    /// Bottom-corner radius of the resting pill, in pixels. Never more than
    /// half the pill's height, so the largest value is a fully round end.
    pub corner_radius: f32,
    /// Bottom-corner radius of the open panel.
    pub corner_radius_open: f32,
    /// How far the concave shoulders reach along the bezel while the pill is
    /// fused to it. Ignored when the notch floats (Position > Down above 0).
    pub shoulder: f32,
    /// Shoulder reach when the panel is open.
    pub shoulder_open: f32,
    /// Strength of the hairline outline, 0 (none) to 2 (twice the theme's).
    pub outline: f32,
    /// Strength of the glassy highlight along the top lip, 0 to 2.
    pub sheen: f32,
    /// Strength of the drop shadow, 0 to 2.
    pub shadow: f32,
}

impl Default for ShapeConfig {
    fn default() -> Self {
        let mut shape = Self {
            preset: ShapePreset::Classic,
            corner_radius: 0.0,
            corner_radius_open: 0.0,
            shoulder: 0.0,
            shoulder_open: 0.0,
            outline: 1.0,
            sheen: 1.0,
            shadow: 1.0,
        };
        shape.apply_preset(ShapePreset::Classic);
        shape
    }
}

impl ShapeConfig {
    pub const MAX_RADIUS: f32 = 60.0;
    pub const MAX_SHOULDER: f32 = 48.0;
    pub const MAX_STRENGTH: f32 = 2.0;
    /// Smallest shoulder kept while fused. Zero would make the outline treat
    /// the top edge as a free edge and stroke a line along the screen's own
    /// edge; a single pixel reads as square and keeps the top fused.
    pub const MIN_FUSED_SHOULDER: f32 = 1.0;

    /// Load a preset's geometry. Strengths are a separate concern (the finish,
    /// not the silhouette) and are left alone.
    pub fn apply_preset(&mut self, preset: ShapePreset) {
        self.preset = preset;
        if let Some((pill, panel, shoulder, shoulder_open)) = preset.geometry() {
            self.corner_radius = pill;
            self.corner_radius_open = panel;
            self.shoulder = shoulder;
            self.shoulder_open = shoulder_open;
        }
    }

    /// Bottom-corner radius at expansion `t` (0 = pill, 1 = panel) for a pill
    /// `pill_height` tall.
    pub fn radius_at(&self, pill_height: f32, t: f32) -> f32 {
        let pill = clean(self.corner_radius, Self::MAX_RADIUS).min(pill_height.max(0.0) * 0.5);
        let panel = clean(self.corner_radius_open, Self::MAX_RADIUS);
        pill + (panel - pill) * t.clamp(0.0, 1.0)
    }

    /// Shoulder reach at expansion `t` while fused to the bezel.
    pub fn shoulder_at(&self, t: f32) -> f32 {
        let pill = clean(self.shoulder, Self::MAX_SHOULDER);
        let panel = clean(self.shoulder_open, Self::MAX_SHOULDER);
        (pill + (panel - pill) * t.clamp(0.0, 1.0)).max(Self::MIN_FUSED_SHOULDER)
    }

    pub fn outline_strength(&self) -> f32 {
        clean(self.outline, Self::MAX_STRENGTH)
    }

    pub fn sheen_strength(&self) -> f32 {
        clean(self.sheen, Self::MAX_STRENGTH)
    }

    pub fn shadow_strength(&self) -> f32 {
        clean(self.shadow, Self::MAX_STRENGTH)
    }
}

/// Clamp a hand-editable number into `0..=max`, treating NaN as 0, so a
/// mistyped `config.json` can never feed the geometry something absurd.
fn clean(value: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, max)
    } else {
        0.0
    }
}

/// The resting pill split into up to three live segments: whatever the notch
/// is showing in the middle, plus a fixed face on either side.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SplitConfig {
    pub enabled: bool,
    /// Face shown left of the main one, if any.
    pub left: Option<SlideKind>,
    /// Face shown right of the main one, if any.
    pub right: Option<SlideKind>,
    /// Hovering a side segment opens the panel straight onto that slide
    /// (when it is in the carousel), instead of onto the main one.
    pub open_hovered: bool,
}

impl Default for SplitConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            left: Some(SlideKind::Clock),
            right: Some(SlideKind::Stats),
            open_hovered: true,
        }
    }
}

/// Satellite pods: small live-activity pills that bud off either side of the
/// notch while something is happening, and merge back into it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PodsConfig {
    pub enabled: bool,
    /// How many pods may show at once, 1 or 2.
    pub max: u32,
    /// A coding agent reported work in progress over the `/activity` webhook.
    pub agents: bool,
    /// The focus timer is running.
    pub timer: bool,
    /// A calendar event is on now or starting soon.
    pub calendar: bool,
    /// Something is playing.
    pub media: bool,
    /// How soon an upcoming event earns a pod, in minutes.
    pub calendar_lead_mins: u32,
}

impl Default for PodsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            max: 2,
            agents: true,
            timer: true,
            calendar: true,
            media: true,
            calendar_lead_mins: 10,
        }
    }
}

impl PodsConfig {
    pub const MAX_PODS: u32 = 2;

    /// The configured limit, clamped to what the notch has room for.
    pub fn limit(&self) -> usize {
        self.max.clamp(1, Self::MAX_PODS) as usize
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotchConfig {
    pub enabled: bool,
    pub monitor_index: usize,
    pub align: NotchAlign,
    /// Nudge from the anchor, in pixels. Positive is right.
    pub offset_x: i32,
    /// Distance from the top of the monitor. 0 keeps the notch fused to the
    /// bezel and enables the concave shoulders; anything else detaches it.
    pub offset_y: i32,
    pub collapsed_width: u32,
    pub collapsed_height: u32,
    pub expanded_width: u32,
    pub expanded_height: u32,
    pub slides: Vec<SlideKind>,
    /// The slide the notch rests on when collapsed. Persisted so the notch
    /// comes back showing whatever you last left it on.
    pub active_slide: usize,
    #[serde(default)]
    pub default_collapsed: CollapsedMode,
    #[serde(default)]
    pub notifications: NotificationConfig,
    #[serde(default)]
    pub border_effect: BorderEffectConfig,
    #[serde(default)]
    pub timer: TimerConfig,
    #[serde(default)]
    pub calendar: CalendarConfig,
    #[serde(default)]
    pub battery: BatteryAlertConfig,
    pub accent: [f32; 4],
    pub surface: [f32; 4],
    #[serde(default = "default_theme")]
    pub theme: NotchTheme,
    pub font_family: String,
    pub clock_24h: bool,
    /// Grace period after the cursor leaves before collapsing, so brushing
    /// past the edge of the panel does not slam it shut.
    pub collapse_delay_ms: u32,
    pub scroll_to_switch: bool,
    pub always_on_top: bool,
    /// When on, the notch stops taking mouse clicks: they land on whatever is
    /// underneath instead. It still opens on hover and still answers the
    /// wheel, so the deck stays usable — only clicking through to the window
    /// below changes.
    ///
    /// Toggled by pressing the left and right mouse buttons together with the
    /// cursor over the notch, because once click-through is on there is no
    /// button left to press to turn it back off.
    #[serde(default)]
    pub click_through: bool,
    /// Silhouette and finish: corner roundness, shoulders, outline, shadow.
    #[serde(default)]
    pub shape: ShapeConfig,
    /// Extra live segments either side of the resting pill.
    #[serde(default)]
    pub split: SplitConfig,
    /// Live-activity pods beside the notch.
    #[serde(default)]
    pub pods: PodsConfig,
    /// How the notch opens and closes, and what the mouse and keyboard do.
    #[serde(default)]
    pub input: InputConfig,
    /// The Now Playing panel.
    #[serde(default)]
    pub media: MediaConfig,
    /// Pinned paths and the folder peek.
    #[serde(default)]
    pub shelf: ShelfConfig,
    /// Clipboard history.
    #[serde(default)]
    pub clipboard: ClipboardConfig,
    /// Multi-provider AI usage polling configuration.
    #[serde(default)]
    pub usage: UsageConfig,
    /// When the notch folds itself into a small tab on the screen edge, and
    /// how big that tab is.
    #[serde(default)]
    pub retract: RetractConfig,
    /// Which one-time deck upgrades have run, so a page added in a release
    /// shows up for existing users once and stays removed if they remove it.
    #[serde(default)]
    pub deck_revision: u32,
    /// Every feature in the order the user arranged them, including the ones
    /// switched off, so turning one back on returns it to its place.
    /// [`NotchConfig::slides`] stays the deck itself (the ones switched on);
    /// this only remembers where the others sit. Empty in configs from
    /// before it existed, which [`NotchConfig::deck_order`] fills in.
    #[serde(default)]
    pub slide_order: Vec<SlideKind>,
}

impl Default for NotchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            monitor_index: 0,
            align: NotchAlign::Center,
            offset_x: 0,
            offset_y: 0,
            collapsed_width: 188,
            collapsed_height: 34,
            expanded_width: 760,
            expanded_height: 208,
            slides: SlideKind::default_deck(),
            active_slide: 0,
            default_collapsed: CollapsedMode::LastActive,
            notifications: NotificationConfig::default(),
            border_effect: BorderEffectConfig::default(),
            timer: TimerConfig::default(),
            calendar: CalendarConfig::default(),
            battery: BatteryAlertConfig::default(),
            accent: [1.0, 0.604, 0.235, 1.0],     // ember
            surface: [0.031, 0.031, 0.043, 0.97], // obsidian
            theme: NotchTheme::Dark,
            font_family: "Geist".to_string(),
            clock_24h: false,
            collapse_delay_ms: 220,
            scroll_to_switch: true,
            always_on_top: true,
            click_through: false,
            shape: ShapeConfig::default(),
            split: SplitConfig::default(),
            pods: PodsConfig::default(),
            input: InputConfig::default(),
            media: MediaConfig::default(),
            shelf: ShelfConfig::default(),
            clipboard: ClipboardConfig::default(),
            usage: UsageConfig::default(),
            retract: RetractConfig::default(),
            deck_revision: NotchConfig::DECK_REVISION,
            slide_order: Vec::new(),
        }
    }
}

impl NotchConfig {
    /// Bump with each page that should appear once for existing users.
    pub const DECK_REVISION: u32 = 2;

    /// Add pages introduced since this config was last saved. Returns whether
    /// anything changed.
    pub fn upgrade_deck(&mut self) -> bool {
        if self.deck_revision >= Self::DECK_REVISION {
            return false;
        }
        // Revision 1: the Shelf.
        if self.deck_revision < 1 && !self.slides.contains(&SlideKind::Shelf) {
            self.slides.push(SlideKind::Shelf);
        }
        // Revision 2: the AI Usage slide and its OpenCode provider.
        if self.deck_revision < 2 {
            if !self.slides.contains(&SlideKind::Usage) {
                self.slides.push(SlideKind::Usage);
            }
            if !self
                .usage
                .providers
                .iter()
                .any(|p| p.eq_ignore_ascii_case("opencodego") || p.eq_ignore_ascii_case("opencode"))
            {
                self.usage.providers.push("opencodego".to_string());
            }
        }
        self.deck_revision = Self::DECK_REVISION;
        true
    }

    /// Every feature, in the user's order, on or off.
    ///
    /// Starts from the remembered [`NotchConfig::slide_order`], adds any kind
    /// it is missing (older configs, features added in a release), then fills
    /// the places held by switched-on features from [`NotchConfig::slides`]
    /// in its order. The deck therefore always wins for the features that are
    /// on — anything that edits it directly, like the Stats switch, still
    /// reads right here — and switched-off features keep their places.
    pub fn deck_order(&self) -> Vec<SlideKind> {
        let mut order: Vec<SlideKind> = Vec::with_capacity(SlideKind::ALL.len());
        for kind in self.slide_order.iter().chain(self.slides.iter()) {
            if !order.contains(kind) {
                order.push(*kind);
            }
        }
        for kind in SlideKind::ALL {
            if !order.contains(&kind) {
                order.push(kind);
            }
        }
        let mut on = self.slides.iter().copied();
        for slot in order.iter_mut() {
            if self.slides.contains(slot) {
                if let Some(kind) = on.next() {
                    *slot = kind;
                }
            }
        }
        order
    }

    /// Store a new arrangement: `order` holds every feature in place, and
    /// the deck becomes those for which `is_on` holds, in that order. The
    /// notch keeps resting on the same face if it is still on. Refuses an
    /// arrangement with nothing on, so the notch always has a face; returns
    /// whether it was applied.
    pub fn set_deck(&mut self, order: Vec<SlideKind>, is_on: impl Fn(SlideKind) -> bool) -> bool {
        let slides: Vec<SlideKind> = order.iter().copied().filter(|k| is_on(*k)).collect();
        if slides.is_empty() {
            return false;
        }
        let resting = self.effective_slides().get(self.clamped_active()).copied();
        if !slides.contains(&SlideKind::Stats) && self.default_collapsed == CollapsedMode::Stats {
            self.default_collapsed = CollapsedMode::LastActive;
        }
        self.active_slide = resting
            .and_then(|kind| slides.iter().position(|k| *k == kind))
            .unwrap_or(0);
        self.slides = slides;
        self.slide_order = order;
        true
    }

    /// Switch a feature on in its remembered place in the order.
    pub fn show_feature(&mut self, kind: SlideKind) {
        let on = self.slides.clone();
        self.set_deck(self.deck_order(), |k| k == kind || on.contains(&k));
    }

    /// Slides, guaranteed non-empty, so the carousel always has something to
    /// land on even if every slide was unchecked in settings.
    /// The deck as it is actually shown.
    ///
    /// Borrowed rather than cloned: this is read several times per frame — by
    /// the placement maths, the carousel blend and the painter — and handing
    /// back a fresh `Vec` each time put a heap allocation on every one of
    /// those calls, sixty times a second, for a list that almost never
    /// changes.
    pub fn effective_slides(&self) -> &[SlideKind] {
        const FALLBACK: [SlideKind; 1] = [SlideKind::Clock];
        if self.slides.is_empty() {
            &FALLBACK
        } else {
            &self.slides
        }
    }

    /// Where the scroll wheel changes pages. Configs from before the
    /// three-way setting only had an on/off switch, which keeps its meaning.
    pub fn scroll_pages(&self) -> ScrollPages {
        self.input.scroll.unwrap_or(if self.scroll_to_switch {
            ScrollPages::Always
        } else {
            ScrollPages::Off
        })
    }

    pub fn clamped_active(&self) -> usize {
        let len = self.effective_slides().len();
        self.active_slide.min(len.saturating_sub(1))
    }

    /// Add or remove only the Stats face, preserving the current face and the
    /// user's order for every other slide.
    pub fn set_stats_enabled(&mut self, enabled: bool) {
        let previous_kind = self.effective_slides().get(self.clamped_active()).copied();
        let previous_index = self.clamped_active();

        if enabled {
            if !self.slides.contains(&SlideKind::Stats) {
                self.slides.push(SlideKind::Stats);
            }
        } else {
            self.slides.retain(|slide| *slide != SlideKind::Stats);
            if self.default_collapsed == CollapsedMode::Stats {
                self.default_collapsed = CollapsedMode::LastActive;
            }
        }

        self.active_slide = previous_kind
            .filter(|kind| self.slides.contains(kind))
            .and_then(|kind| self.slides.iter().position(|slide| *slide == kind))
            .unwrap_or_else(|| {
                if self.slides.is_empty() {
                    0
                } else {
                    previous_index.min(self.slides.len() - 1)
                }
            });
    }

    /// Clamps configurable notch sub-structures to valid bounds.
    pub fn clamp(&mut self) {
        self.usage.clamp();
        self.retract.clean();
    }

    /// Make Stats the resting face without disturbing the carousel position.
    pub fn set_stats_default(&mut self, enabled: bool) {
        if enabled {
            if !self.slides.contains(&SlideKind::Stats) {
                self.slides.push(SlideKind::Stats);
            }
            self.default_collapsed = CollapsedMode::Stats;
        } else if self.default_collapsed == CollapsedMode::Stats {
            self.default_collapsed = CollapsedMode::LastActive;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_builtin_slide_id_keeps_the_name_the_slide_always_had() {
        for kind in SlideKind::ALL {
            let id = SlideId::Builtin(kind);
            let encoded = serde_json::to_value(&id).unwrap();
            assert_eq!(
                encoded,
                serde_json::to_value(kind).unwrap(),
                "{kind:?} must serialise exactly as before"
            );
            let decoded: SlideId = serde_json::from_value(encoded).unwrap();
            assert_eq!(decoded, id);
        }

        // The strings an existing config.json already holds.
        for (json, kind) in [
            ("\"Clock\"", SlideKind::Clock),
            ("\"Media\"", SlideKind::Media),
            ("\"Usage\"", SlideKind::Usage),
            ("\"Clipboard\"", SlideKind::Clipboard),
        ] {
            let decoded: SlideId = serde_json::from_str(json).unwrap();
            assert_eq!(decoded, SlideId::Builtin(kind));
        }
    }

    #[test]
    fn a_plugin_slide_id_is_prefixed_and_round_trips() {
        let id = SlideId::Plugin(PluginId::parse("weather").unwrap());
        assert_eq!(
            serde_json::to_value(&id).unwrap(),
            serde_json::json!("plugin:weather")
        );
        let decoded: SlideId = serde_json::from_str("\"plugin:weather\"").unwrap();
        assert_eq!(decoded, id);
        assert_eq!(decoded.plugin_id().map(PluginId::as_str), Some("weather"));
        assert_eq!(decoded.as_builtin(), None);
        assert!(decoded.is_plugin());
    }

    #[test]
    fn a_deck_of_slide_ids_mixes_builtins_and_plugins() {
        let raw = r#"["Clock","plugin:weather","Media","plugin:music"]"#;
        let deck: Vec<SlideId> = serde_json::from_str(raw).unwrap();
        assert_eq!(
            deck,
            vec![
                SlideId::Builtin(SlideKind::Clock),
                SlideId::Plugin(PluginId::parse("weather").unwrap()),
                SlideId::Builtin(SlideKind::Media),
                SlideId::Plugin(PluginId::parse("music").unwrap()),
            ]
        );
        assert_eq!(
            serde_json::to_string(&deck).unwrap(),
            r#"["Clock","plugin:weather","Media","plugin:music"]"#
        );
    }

    #[test]
    fn a_slide_id_refuses_unknown_slides_and_bad_plugin_ids() {
        for bad in [
            "\"Nope\"",
            "\"clock\"",
            "\"\"",
            "\"plugin:\"",
            "\"plugin:Weather\"",
            "\"plugin:../escape\"",
            "\"plugin:wea ther\"",
            "7",
        ] {
            assert!(
                serde_json::from_str::<SlideId>(bad).is_err(),
                "{bad} should not deserialize"
            );
        }
    }

    #[test]
    fn slide_id_helpers_convert_both_ways() {
        assert_eq!(
            SlideId::from(SlideKind::Timer),
            SlideId::Builtin(SlideKind::Timer)
        );
        assert_eq!(
            SlideId::from(PluginId::parse("weather").unwrap()),
            SlideId::Plugin(PluginId::parse("weather").unwrap())
        );
        assert_eq!(
            SlideId::builtin(SlideKind::Shelf).as_builtin(),
            Some(SlideKind::Shelf)
        );
        assert!(!SlideId::builtin(SlideKind::Shelf).is_plugin());
        assert_eq!(SlideId::builtin(SlideKind::Shelf).plugin_id(), None);
        assert_eq!(
            SlideId::plugin(PluginId::parse("weather").unwrap()).as_builtin(),
            None
        );
    }
}
