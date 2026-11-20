//! Translucent glass behind the settings window on Linux.
//!
//! On Wayland (including KDE Plasma 6), the compositor natively alpha-blends
//! transparent windows over the desktop and blurred surfaces behind them,
//! so [`super::theme`] paints translucent tints directly over a transparent
//! `eframe` viewport (`ViewportBuilder::with_transparent(true)`).

use eframe::egui;

/// Configure the viewport builder for translucent glass rendering on Linux.
pub fn configure_viewport(builder: egui::ViewportBuilder) -> egui::ViewportBuilder {
    builder.with_transparent(true)
}

/// Returns whether the current Linux display session supports window
/// translucency (Wayland always composites; X11 sessions generally run a
/// compositor on modern desktops like KDE Plasma 6).
pub fn apply() -> bool {
    let is_wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE")
            .map(|v| v.eq_ignore_ascii_case("wayland"))
            .unwrap_or(false);
    if is_wayland {
        return true;
    }
    // On X11, fall back to translucent if DISPLAY is present (modern DEs run KWin/Picom).
    std::env::var_os("DISPLAY").is_some()
}
