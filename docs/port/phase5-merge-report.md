# Phase 5 Merge Report

## Summary of Changes

1. **`crates/venu-platform-linux/Cargo.toml`**:
   - Added `ksni = { version = "0.3", features = ["blocking"] }`, `rfd = "0.15"`, `eframe = "0.29"`, `egui = "0.29"`, `parking_lot = "0.12"`, `serde_json = "1.0"`.

2. **`crates/venu-platform-linux/src/lib.rs`**:
   - Exported `pub mod autostart; pub mod dialogs; pub mod gui; pub mod tray; pub mod wallpaper;`.
   - Removed the old `Stub`/placeholder `LinuxTrayIcon`, `LinuxAutostart`, and `LinuxFileDialog` definitions so `LinuxPlatform` wires the real implementations from `tray.rs`, `autostart.rs`, and `dialogs.rs`.

3. **GUI & Preview Fixes (`crates/venu-platform-linux/src/gui/`)**:
   - `gui/mod.rs`: Added `open_settings_standalone(AppConfig)`, updated `linux_stats` to call `SystemStats::sample()` and `LinuxPowerProvider::power_state()` matching `venu_core::platform::StatsSnapshot`, and fixed `f32` literal suffixes and unused imports for `-D warnings`.
   - `gui/control_pages.rs`: Replaced `dirs::picture_dir()` with `$XDG_PICTURES_DIR` / `$HOME/Pictures` lookup in `screenshots_folder()`.
   - `gui/effect_preview.rs` & `gui/notch_preview.rs`: Removed `.target` field assignments on `venu_core::notch::anim::Spring` (which tracks `value` and `velocity`).
   - `gui/color_picker.rs`, `gui/theme.rs`, `gui/wallpaper.rs`: Added explicit `_f32` suffixes to float literals in `Stroke::new(...)` calls for `-D warnings` cleanliness.

4. **Event Loop, Tray, Settings Subprocess, Config Reload & Wallpaper (`crates/venu-platform-linux/src/window.rs`)**:
   - Initialized `LinuxTrayIcon` inside `LinuxAppLoop` and synchronized `pinned` and `click_through` states.
   - Dispatched `TrayAction::{OpenNotch, OpenSettings, TogglePin, ToggleClickThrough, ResetControls, Quit}` in `poll_sources()`.
   - Connected `MenuCommand::Settings` (and added "Open Settings" to the notch context menu) and `TrayAction::OpenSettings` to `open_settings()`, which spawns `std::env::current_exe()` with `--settings` (preventing duplicate child processes). This avoids `winit`/`eframe` main-thread `EventLoop` conflicts with `smithay-client-toolkit` on Wayland.
   - Polled `AppConfig::config_path()` modification time in `refresh_slow_poll()` and reloaded `AppConfig` when changed on disk.
   - Wired `wallpaper::load_wallpaper_preview()` for `PaintInputs.wallpaper` when `cfg.wallpaper.has_image()` is set, and `wallpaper::active_plasma_wallpaper()` + `wallpaper::extract_accent_from_path()` for adaptive accent updates when the notch accent is still at its default/adaptive slot.

5. **CLI Entry Point (`crates/venu/src/main.rs`)**:
   - Wired `--settings` (via `settings_visible_from_args`) to launch `venu_platform_linux::gui::open_settings_standalone(config)` (with optional `--smoke-secs` timeout support).

## Verification Outputs

### 1. `RUSTFLAGS="-D warnings" cargo check --workspace --offline`

```text
    Checking venu-platform-linux v0.6.1 (/home/efe/project/deneme/crates/venu-platform-linux)
    Checking venu v0.6.1 (/home/efe/project/deneme/crates/venu)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.63s
```
Exit code: `0`

### 2. `cargo test --workspace --offline`

- `venu-core` unit tests: `102 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`
- `venu-platform-linux` unit tests: `29 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`
- `venu-platform-linux` `tests/golden_renders.rs`: `7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`
- `venu-platform-linux` `tests/renderer_smoke.rs`: `6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`
- `venu-platform-win` unit tests: `0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`
- Doc-tests (`venu_core`, `venu_platform_linux`, `venu_platform_win`): `0 passed; 0 failed`

Exit code: `0`

### 3. `cargo run -p venu --offline -- --smoke-secs 3`

```text
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.18s
     Running `target/debug/venu --smoke-secs 3`
venu 0.6.1 (platform: linux-wayland)
[venu-hotkeys] failed to register shortcut 0: global hotkeys unavailable (KGlobalAccel.doRegister unavailable: org.freedesktop.DBus.Error.UnknownMethod: No such method 'doRegister' in interface 'org.kde.KGlobalAccel' at object path '/kglobalaccel' (signature '(ssss)'); org.freedesktop.portal.GlobalShortcuts (v2) requires an interactive portal session; configure shortcuts in your desktop environment or run under KDE KGlobalAccel)
[venu-hotkeys] failed to register shortcut 1: global hotkeys unavailable (KGlobalAccel.doRegister unavailable: org.freedesktop.DBus.Error.UnknownMethod: No such method 'doRegister' in interface 'org.kde.KGlobalAccel' at object path '/kglobalaccel' (signature '(ssss)'); org.freedesktop.portal.GlobalShortcuts (v2) requires an interactive portal session; configure shortcuts in your desktop environment or run under KDE KGlobalAccel)
venu exited cleanly: frames=122 elapsed=3.00s avg_fps=40.6
```
Exit code: `0`
