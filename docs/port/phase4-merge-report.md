# Phase 4 Merge Report

## Summary

All Phase 4 Linux platform modules have been wired into `LinuxPlatform` (`crates/venu-platform-linux/src/lib.rs`) and the live Wayland Layer-Shell event loop (`crates/venu-platform-linux/src/window.rs`), with required dependencies enabled in `crates/venu-platform-linux/Cargo.toml`.

## Wired Modules & Traits

- **Cargo dependencies (`crates/venu-platform-linux/Cargo.toml`)**: Added `ureq = "2"`, `sysinfo = "0.33"`, `nvml-wrapper = "0.10"`, `arboard = "3"`, `notify = "7"`, and enabled `"jpeg"` and `"webp"` alongside `"png"` on `image`.
- **`LinuxPlatform` (`crates/venu-platform-linux/src/lib.rs`)**: Declared `audio`, `clipboard`, `hotkeys`, `media`, `notifications`, `power`, `stats`, `toggles`, and `webhook` modules, and wired `LinuxMediaProvider`, `LinuxNotificationProvider`, `LinuxAudioControl`, `LinuxPowerProvider`, `LinuxSystemStats`, `LinuxClipboard`, and `LinuxGlobalHotkeys` into `LinuxPlatform`.
- **Live Event Loop (`crates/venu-platform-linux/src/window.rs`)**:
  - **Media (`LinuxMediaProvider`)**: Feeds `MediaSnapshot` and album `artwork()` into `PaintInputs`, drives `PodCandidates::media`, and dispatches `Hit::Pill` / `Hit::Media` (`prev_track`, `play_pause`, `next_track`).
  - **Notifications & Webhooks (`LinuxNotificationProvider`, `WebhookServer`)**: Drains captured D-Bus notifications and local HTTP/Unix socket webhook events into `venu_core::notch::notify` (`global_store()`, `start_activity()`, `stop_activity()`, `update_usage()`), ticks toast lifetimes, and handles `Hit::NotifRow`, `Hit::NotifBack`, `Hit::NotifDismiss`, and `Hit::NotifClear`.
  - **System Stats & Power (`LinuxSystemStats`, `LinuxPowerProvider`)**: Periodically samples CPU/RAM/GPU and UPower/sysfs power state into `StatsView` for `PaintInputs`.
  - **Audio & Quick Toggles (`LinuxAudioControl`, `LinuxToggles`)**: Syncs mic mute, sound mute, KDE dark mode, and ScreenSaver keep-awake into `ToggleStates` and handles `Hit::Toggle` clicks.
  - **Clipboard (`LinuxClipboard`)**: Tracks clipboard history when enabled, populates `PaintInputs::clipboard_latest` / `clipboard_history`, and handles `Hit::Clip` / `Hit::ClipClear`.
  - **Global Hotkeys (`LinuxGlobalHotkeys`)**: Registers `cfg.notch.input.hotkeys()` and dispatches triggered shortcuts (toggle notch, toggle click-through, pause/resume hover).
  - **Shelf (`LinuxShelfBackend`, `LinuxFolderWatcher`)**: Registers `LinuxShelfBackend` using `notify::RecommendedWatcher` for folder watching and `xdg-open` for `open` / `reveal`, and handles `Hit::Shelf` clicks.
- **`venu-core` (`crates/venu-core/src/notch/notify.rs`)**: Exposed `update_usage`, `start_activity`, and `stop_activity` so `WebhookServer` events integrate directly with the shared notification/activity/usage stores.

## Verification

- `RUSTFLAGS="-D warnings" cargo check --workspace --offline`: passed (0 errors, 0 warnings).
- `cargo test --workspace --offline`: **134 passed, 0 failed**:
  - `venu-core`: 102 passed
  - `venu-platform-linux` unit tests: 19 passed
  - `venu-platform-linux` `golden_renders`: 7 passed
  - `venu-platform-linux` `renderer_smoke`: 6 passed
- `cargo run -p venu --offline -- --smoke-secs 3`: exited cleanly with code `0` (`frames=124 elapsed=3.01s avg_fps=41.2`).

## Remaining Items for Phase 5

- Settings UI (`egui` / `eframe`)
- System tray icon (`ksni`)
- Native file/folder dialogs (`rfd`)
- XDG autostart (`~/.config/autostart/venu.desktop`)
- Wallpaper rendering & accent color extraction
