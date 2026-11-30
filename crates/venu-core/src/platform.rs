//! Platform abstraction traits for Venu.
//!
//! `venu-core` is strictly platform-independent. Platform backends
//! (`venu-platform-linux`, `venu-platform-win`) implement these traits so the
//! core state machine, geometry, animations, and settings can drive any OS
//! backend without conditional compilation inside the core logic.

use std::path::PathBuf;

use crate::config::Hotkey;
use crate::notch::layout::Rect;
use crate::notch::theme::Rgba;

/// 2D point in logical or physical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

/// 2D size in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}

impl Size {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// Vector path command in logical coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

/// Fill or stroke paint brush.
#[derive(Debug, Clone, PartialEq)]
pub enum Brush {
    Solid(Rgba),
    LinearGradient {
        start: Point,
        end: Point,
        stops: Vec<(f32, Rgba)>,
    },
    RadialGradient {
        center: Point,
        radius: f32,
        stops: Vec<(f32, Rgba)>,
    },
}

impl From<Rgba> for Brush {
    fn from(color: Rgba) -> Self {
        Self::Solid(color)
    }
}

/// Stroke configuration for outlined primitives and paths.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StrokeStyle {
    pub width: f32,
    pub round_cap: bool,
    pub round_join: bool,
}

impl Default for StrokeStyle {
    fn default() -> Self {
        Self {
            width: 1.0,
            round_cap: false,
            round_join: false,
        }
    }
}

impl StrokeStyle {
    pub const fn new(width: f32) -> Self {
        Self {
            width,
            round_cap: false,
            round_join: false,
        }
    }

    pub const fn rounded(width: f32) -> Self {
        Self {
            width,
            round_cap: true,
            round_join: true,
        }
    }
}

/// Horizontal text alignment within a layout rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Vertical text alignment within a layout rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextVAlign {
    #[default]
    Top,
    Center,
    Bottom,
}

/// Font weight ramp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontWeight {
    #[default]
    Normal,
    Medium,
    SemiBold,
    Bold,
    /// `DWRITE_FONT_WEIGHT_EXTRA_BOLD` (800). Headings use this weight
    /// upstream; the bundled faces ship an 800 cut for it.
    ExtraBold,
}

/// Text formatting options for measurement and drawing.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    pub family: Option<String>,
    pub size: f32,
    pub weight: FontWeight,
    pub italic: bool,
    pub ellipsis: bool,
    pub align: TextAlign,
    pub valign: TextVAlign,
    pub wrap: bool,
    /// Extra advance added after every glyph on a run, in logical pixels.
    ///
    /// This mirrors DirectWrite's character spacing (`set_tracking`): the
    /// Windows painter widens uppercase micro-headings (`TRACK_LABEL`) so
    /// they breathe. `0.0` is the untouched layout.
    pub tracking: f32,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            family: None,
            size: 13.0,
            weight: FontWeight::Normal,
            italic: false,
            ellipsis: false,
            align: TextAlign::Left,
            valign: TextVAlign::Top,
            wrap: false,
            tracking: 0.0,
        }
    }
}

/// Opaque handle for an uploaded RGBA image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ImageId(pub u64);

/// Straight-alpha RGBA8 pixel buffer for image upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImageData {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Configuration for creating or updating the notch overlay window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverlayWindowConfig {
    pub bounds: Rect,
    pub click_through: bool,
    pub exclude_from_capture: bool,
}

/// Window / overlay surface management (e.g. Win32 layered window or Wayland layer-shell).
pub trait OverlayWindow {
    fn set_bounds(&mut self, bounds: Rect);
    fn set_click_through(&mut self, enabled: bool);
    fn set_exclude_from_capture(&mut self, exclude: bool);
    fn is_visible(&self) -> bool;
    fn show(&mut self);
    fn hide(&mut self);
    fn monitor_work_area(&self) -> Option<Rect>;
    fn cursor_position(&self) -> Option<Point>;
    fn is_foreground_fullscreen(&self) -> bool;
}

/// 2D vector/text renderer abstraction (e.g. Direct2D/DirectWrite or tiny-skia/cosmic-text).
pub trait Renderer2D {
    fn begin_frame(&mut self, width: u32, height: u32, scale: f32);
    fn clear(&mut self, color: Rgba);
    fn fill_rect(&mut self, rect: Rect, brush: &Brush);
    fn stroke_rect(&mut self, rect: Rect, stroke: StrokeStyle, brush: &Brush);
    fn fill_rounded_rect(&mut self, rect: Rect, radius: f32, brush: &Brush);
    fn stroke_rounded_rect(&mut self, rect: Rect, radius: f32, stroke: StrokeStyle, brush: &Brush);
    fn fill_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, brush: &Brush);
    fn stroke_ellipse(
        &mut self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        stroke: StrokeStyle,
        brush: &Brush,
    );
    fn draw_line(&mut self, a: Point, b: Point, stroke: StrokeStyle, brush: &Brush);
    fn fill_path(&mut self, path: &[PathCmd], brush: &Brush);
    fn stroke_path(&mut self, path: &[PathCmd], stroke: StrokeStyle, brush: &Brush);
    fn upload_image(&mut self, id: ImageId, data: &ImageData);
    fn evict_image(&mut self, id: ImageId);
    fn draw_image(&mut self, id: ImageId, dst: Rect, corner_radius: f32, opacity: f32);
    fn push_clip_rect(&mut self, rect: Rect);
    fn pop_clip_rect(&mut self);
    fn push_clip_path(&mut self, path: &[PathCmd]);
    fn pop_clip_path(&mut self);
    fn push_opacity(&mut self, alpha: f32);
    fn pop_opacity(&mut self);

    /// Squash the finished frame towards `anchor` (logical px) by `scale`, with
    /// `opacity`. Used by the fold animation; the default is a no-op.
    ///
    /// This is a *post*-composite: it runs once, after everything else has
    /// been drawn, so the silhouette and its contents can never separate into
    /// a stretched texture and a shape. Backends that cannot reach their
    /// framebuffer at this stage simply fold instantly instead.
    fn compose_squash(&mut self, _scale: (f32, f32), _anchor: Point, _opacity: f32) {}

    fn set_transform(&mut self, matrix: [f32; 6]);
    fn reset_transform(&mut self);
    fn measure_text(&mut self, text: &str, style: &TextStyle, max_width: f32) -> Size;
    fn draw_text(&mut self, text: &str, style: &TextStyle, rect: Rect, color: Rgba);
    fn end_frame(&mut self);
}

/// Snapshot of currently playing media.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaSnapshot {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub is_playing: bool,
    pub has_session: bool,
    pub position_secs: u64,
    pub duration_secs: u64,
}

/// Media session provider and transport controls (SMTC on Windows, MPRIS2 on
/// Linux).
pub trait MediaProvider {
    fn snapshot(&self) -> MediaSnapshot;
    fn play_pause(&mut self);
    fn next_track(&mut self);
    fn prev_track(&mut self);

    /// Jump to an absolute position on the current track.
    ///
    /// Defaults to doing nothing: seeking needs the backend to own the
    /// position, and a backend that cannot seek should not pretend it did.
    fn set_position_secs(&mut self, _secs: u64) {}
}

/// Native OS notification listener / forwarder.
pub trait NotificationProvider {
    fn is_supported(&self) -> bool;
    fn set_enabled(&mut self, enabled: bool);
    fn set_toast_duration_secs(&mut self, secs: u64);
    fn poll(&mut self);
}

/// System audio volume / mute / device control.
pub trait AudioControl {
    fn volume_percent(&self) -> Option<u8>;
    fn set_volume_percent(&mut self, percent: u8);
    fn is_muted(&self) -> Option<bool>;
    fn set_muted(&mut self, muted: bool);

    /// Current output loudness, 0..1, if this backend has a meter.
    ///
    /// `None` means "no meter here", not "silence": the wave falls back to a
    /// resting line rather than inventing motion. The default keeps every
    /// other backend compiling without a meter.
    fn peak_level(&self) -> Option<f32> {
        None
    }
}

/// Battery / AC power state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PowerState {
    pub on_ac: bool,
    pub battery_percent: Option<u8>,
    pub charging: bool,
}

/// Power and battery state provider.
pub trait PowerProvider {
    fn power_state(&self) -> PowerState;
}

/// Live CPU, memory, and network/disk stats snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct StatsSnapshot {
    pub cpu_percent: f32,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub gpu_percent: Option<f32>,
}

/// System resource monitor.
pub trait SystemStats {
    fn sample(&mut self) -> StatsSnapshot;
}

/// System tray icon and menu integration.
pub trait TrayIcon {
    fn set_visible(&mut self, visible: bool);
    fn set_tooltip(&mut self, tooltip: &str);
    fn poll_events(&mut self);
}

/// OS login autostart registration.
pub trait Autostart {
    fn is_managed_by_os(&self) -> bool;
    fn is_enabled(&self) -> bool;
    fn set_enabled(&mut self, enabled: bool) -> Result<(), String>;
}

/// Native file/folder picker dialog.
pub trait FileDialog {
    fn pick_file(&self, title: &str, extensions: &[&str]) -> Option<PathBuf>;
    fn pick_folder(&self, title: &str) -> Option<PathBuf>;
}

/// System clipboard access.
pub trait Clipboard {
    fn read_text(&self) -> Option<String>;
    fn write_text(&mut self, text: &str) -> Result<(), String>;
}

/// Global keyboard shortcut registration.
pub trait GlobalHotkeys {
    fn register(&mut self, id: usize, hotkey: &Hotkey) -> Result<(), String>;
    fn unregister_all(&mut self);
    fn poll_triggered(&mut self) -> Option<usize>;
}

/// Top-level platform bundle combining all OS-specific capabilities.
pub trait Platform {
    type Window: OverlayWindow;
    type Renderer: Renderer2D;
    type Media: MediaProvider;
    type Notifications: NotificationProvider;
    type Audio: AudioControl;
    type Power: PowerProvider;
    type Stats: SystemStats;
    type Tray: TrayIcon;
    type AutostartImpl: Autostart;
    type Dialogs: FileDialog;
    type ClipboardImpl: Clipboard;
    type Hotkeys: GlobalHotkeys;

    fn name(&self) -> &'static str;
    fn window(&mut self) -> &mut Self::Window;
    fn renderer(&mut self) -> &mut Self::Renderer;
    fn media(&mut self) -> &mut Self::Media;
    fn notifications(&mut self) -> &mut Self::Notifications;
    fn audio(&mut self) -> &mut Self::Audio;
    fn power(&mut self) -> &mut Self::Power;
    fn stats(&mut self) -> &mut Self::Stats;
    fn tray(&mut self) -> &mut Self::Tray;
    fn autostart(&mut self) -> &mut Self::AutostartImpl;
    fn dialogs(&self) -> &Self::Dialogs;
    fn clipboard(&mut self) -> &mut Self::ClipboardImpl;
    fn hotkeys(&mut self) -> &mut Self::Hotkeys;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_style_defaults_leave_glyphs_untracked() {
        let style = TextStyle::default();
        assert_eq!(style.tracking, 0.0);
        assert_eq!(style.weight, FontWeight::Normal);
    }

    #[test]
    fn extra_bold_is_its_own_weight() {
        // Upstream headings ask for DWRITE_FONT_WEIGHT_EXTRA_BOLD (800);
        // collapsing it into Bold would paint them a step lighter.
        assert_ne!(FontWeight::ExtraBold, FontWeight::Bold);
    }
}
