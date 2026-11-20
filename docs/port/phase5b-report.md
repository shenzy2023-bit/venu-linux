# Phase 5b Report: Venu Settings UI (`egui` / `eframe`) Linux Port

## Summary
Ported the complete Venu Settings UI from `venu-src/src/gui/` into `crates/venu-platform-linux/src/gui/` without modifying `Cargo.toml`, `lib.rs`, or `window.rs`.

## Ported Modules (`crates/venu-platform-linux/src/gui/`)
- `mod.rs` — Main `SettingsApp` (`eframe::App`), navigation rail, search, title bar, all Settings pages & tabs, XDG autostart (`~/.config/autostart/venu.desktop`), D-Bus desktop notifications section, Linux system stats integration (`LinuxSystemStats`), config save (`AppConfig::save()`), `dirty: Arc<AtomicBool>` notification, and entry points:
  - `pub fn open_settings_window(config: Arc<RwLock<AppConfig>>, dirty: Arc<AtomicBool>)`
  - `pub fn open_settings_window_with_callback(config: Arc<RwLock<AppConfig>>, dirty: Arc<AtomicBool>, on_config_changed: Option<Arc<dyn Fn() + Send + Sync>>)`
  - `pub fn wake_settings_window() -> bool`
- `control_pages.rs` — Ported Control/Shelf/Clipboard/Hotkeys pages; clipboard clear uses `crate::clipboard::LinuxClipboard` via `venu_core::platform::Clipboard`.
- `color_picker.rs` — High-precision HSV/RGB/HEX/Alpha color picker component.
- `notch_preview.rs` — Live miniature notch preview wired to `venu_core::notch::paint::Painter` + `crate::renderer::LinuxRenderer`, converting the premultiplied RGBA8 `tiny_skia::Pixmap` buffer into `egui::ColorImage::from_rgba_premultiplied` / `egui::TextureHandle`.
- `effect_preview.rs` — Live animated border effect preview wired to `venu_core::notch::paint::Painter` + `crate::renderer::LinuxRenderer` -> `egui::ColorImage` / `egui::TextureHandle`.
- `theme.rs` — Glass palette and `egui::Visuals` styling.
- `font_setup.rs` — Loads `PlusJakartaSans.ttf` and `NotoSansDevanagari.ttf` via `include_bytes!("../../assets/fonts/...")` plus optional Linux system `NotoColorEmoji.ttf` fallback.
- `glass.rs` — Replaces Win32 DWM acrylic calls with `egui::ViewportBuilder::with_transparent(true)` (`configure_viewport`) and Wayland/X11 compositor detection (`apply`).
- `filedlg.rs` — Replaces Win32 `GetOpenFileNameW` with `venu_core::platform::FileDialog` support and a `NativeFileDialog` backend using `kdialog` (native on KDE Plasma 6) / `zenity`.
- `wallpaper.rs` — Interactive cover-fit wallpaper framing preview.
- Copied `venu-src/assets/icon.png` to `crates/venu-platform-linux/assets/icon.png` for the sidebar brand logo.

## Required `Cargo.toml` & `lib.rs` Wiring
To enable `gui` in `crates/venu-platform-linux`:
1. Add to `crates/venu-platform-linux/Cargo.toml` `[dependencies]`:
   ```toml
   eframe = "0.29"
   egui = "0.29"
   parking_lot = "0.12"
   serde_json = "1.0"
   ```
2. Add `pub mod gui;` to `crates/venu-platform-linux/src/lib.rs`.

## Verification
- Verified `cargo check --offline -p venu-platform-linux` passes (exit code 0) with `Cargo.toml`, `lib.rs`, and `window.rs` untouched.
- Verified zero `windows::` imports remain across `crates/venu-platform-linux/src/gui/*.rs`.
