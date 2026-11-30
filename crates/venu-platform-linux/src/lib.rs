//! Linux platform backend implementing [`venu_core::platform::Platform`]
//! with Wayland overlay window, MPRIS media, D-Bus notifications, PipeWire/PulseAudio,
//! UPower battery, sysinfo/NVML stats, arboard clipboard, and KDE/Portal hotkeys.

pub mod audio;
pub mod autostart;
pub mod calendar_bridge;
pub mod clipboard;
pub mod dialogs;
pub mod edge_overlay;
pub mod flash;
pub mod fullscreen;
#[cfg(feature = "settings-ui")]
pub mod gui;
pub mod hooks_setup;
pub mod hotkeys;
pub mod ipc;
pub mod media;
pub mod notifications;
pub mod plugin_host;
pub mod power;
pub mod renderer;
pub(crate) mod runtime_dir;
pub mod shelf_icons;
pub mod stats;
pub mod system_poller;
pub mod toggles;
pub mod tray;
pub mod usage_poller;
pub mod wallpaper;
pub mod webhook;
pub mod window;

use audio::LinuxAudioControl;
use autostart::LinuxAutostart;
use clipboard::LinuxClipboard;
use dialogs::LinuxFileDialog;
use hotkeys::LinuxGlobalHotkeys;
use media::LinuxMediaProvider;
use notifications::LinuxNotificationProvider;
use power::LinuxPowerProvider;
use renderer::LinuxRenderer;
use stats::LinuxSystemStats;
use tray::LinuxTrayIcon;
use venu_core::notch::layout::Rect;
use venu_core::platform::{OverlayWindow, Platform, Point};

#[derive(Default)]
pub struct LinuxOverlayWindow {
    bounds: Rect,
    visible: bool,
}

impl OverlayWindow for LinuxOverlayWindow {
    fn set_bounds(&mut self, bounds: Rect) {
        self.bounds = bounds;
    }

    fn set_click_through(&mut self, _enabled: bool) {}

    fn set_exclude_from_capture(&mut self, _exclude: bool) {}

    fn is_visible(&self) -> bool {
        self.visible
    }

    fn show(&mut self) {
        self.visible = true;
    }

    fn hide(&mut self) {
        self.visible = false;
    }

    fn monitor_work_area(&self) -> Option<Rect> {
        Some(self.bounds)
    }

    fn cursor_position(&self) -> Option<Point> {
        None
    }

    fn is_foreground_fullscreen(&self) -> bool {
        false
    }
}

/// Re-export for compatibility.
pub type LinuxRenderer2D = LinuxRenderer;

/// Top-level Linux platform backend.
/// Stable name used by `venu` startup logging without constructing the whole
/// platform bundle (doing so used to register a second tray icon).
pub const PLATFORM_NAME: &str = "linux-wayland";

#[derive(Default)]
pub struct LinuxPlatform {
    window: LinuxOverlayWindow,
    renderer: LinuxRenderer,
    media: LinuxMediaProvider,
    notifications: LinuxNotificationProvider,
    audio: LinuxAudioControl,
    power: LinuxPowerProvider,
    stats: LinuxSystemStats,
    tray: LinuxTrayIcon,
    autostart: LinuxAutostart,
    dialogs: LinuxFileDialog,
    clipboard: LinuxClipboard,
    hotkeys: LinuxGlobalHotkeys,
}

impl LinuxPlatform {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Platform for LinuxPlatform {
    type Window = LinuxOverlayWindow;
    type Renderer = LinuxRenderer;
    type Media = LinuxMediaProvider;
    type Notifications = LinuxNotificationProvider;
    type Audio = LinuxAudioControl;
    type Power = LinuxPowerProvider;
    type Stats = LinuxSystemStats;
    type Tray = LinuxTrayIcon;
    type AutostartImpl = LinuxAutostart;
    type Dialogs = LinuxFileDialog;
    type ClipboardImpl = LinuxClipboard;
    type Hotkeys = LinuxGlobalHotkeys;

    fn name(&self) -> &'static str {
        PLATFORM_NAME
    }

    fn window(&mut self) -> &mut Self::Window {
        &mut self.window
    }

    fn renderer(&mut self) -> &mut Self::Renderer {
        &mut self.renderer
    }

    fn media(&mut self) -> &mut Self::Media {
        &mut self.media
    }

    fn notifications(&mut self) -> &mut Self::Notifications {
        &mut self.notifications
    }

    fn audio(&mut self) -> &mut Self::Audio {
        &mut self.audio
    }

    fn power(&mut self) -> &mut Self::Power {
        &mut self.power
    }

    fn stats(&mut self) -> &mut Self::Stats {
        &mut self.stats
    }

    fn tray(&mut self) -> &mut Self::Tray {
        &mut self.tray
    }

    fn autostart(&mut self) -> &mut Self::AutostartImpl {
        &mut self.autostart
    }

    fn dialogs(&self) -> &Self::Dialogs {
        &self.dialogs
    }

    fn clipboard(&mut self) -> &mut Self::ClipboardImpl {
        &mut self.clipboard
    }

    fn hotkeys(&mut self) -> &mut Self::Hotkeys {
        &mut self.hotkeys
    }
}
