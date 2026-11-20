# Phase 4c Report – Audio, Stats (NVML), Quick Toggles, Clipboard, Global Hotkeys

## Files Created
- `crates/venu-platform-linux/src/audio.rs` (`LinuxAudioControl`)
- `crates/venu-platform-linux/src/stats.rs` (`LinuxSystemStats`)
- `crates/venu-platform-linux/src/toggles.rs` (`LinuxToggles`)
- `crates/venu-platform-linux/src/clipboard.rs` (`LinuxClipboard`)
- `crates/venu-platform-linux/src/hotkeys.rs` (`LinuxGlobalHotkeys`)

(`Cargo.toml`, `lib.rs`, and `window.rs` were left untouched per task instructions.)

## Required `crates/venu-platform-linux/Cargo.toml` Dependencies
When wiring these modules into `crates/venu-platform-linux/Cargo.toml`, ensure the following dependencies are present (matching the offline cache):

```toml
sysinfo = "0.33"       # resolved 0.33.1
nvml-wrapper = "0.10"  # resolved 0.10.0
arboard = "3"          # resolved 3.7.0
zbus = "5.19.0"        # already present in Cargo.toml
```

And in `crates/venu-platform-linux/src/lib.rs`:
```rust
pub mod audio;
pub mod clipboard;
pub mod hotkeys;
pub mod stats;
pub mod toggles;
```

## Implementation Summary
1. **`audio.rs` (`LinuxAudioControl`)**: Implements `venu_core::platform::AudioControl` using `wpctl` (`@DEFAULT_AUDIO_SINK@`) with `pactl` (`@DEFAULT_SINK@`) fallback for volume and mute, plus `mic_muted()` / `set_mic_muted(bool)` on `@DEFAULT_AUDIO_SOURCE@` (`@DEFAULT_SOURCE@` fallback).
2. **`stats.rs` (`LinuxSystemStats`)**: Implements `venu_core::platform::SystemStats` using `sysinfo` 0.33 for global CPU% and physical RAM used/total GiB, and `nvml-wrapper` 0.10 (`Nvml::init()` -> `device_by_index(0)?.utilization_rates()?.gpu`) for NVIDIA GPU utilization with clean `None` fallback.
3. **`toggles.rs` (`LinuxToggles`)**: Implements `is_dark_mode()` / `set_dark_mode(bool)` via `kreadconfig6 --group General --key ColorScheme` and `plasma-apply-colorscheme` (`BreezeDark` / `BreezeLight`), and `is_keep_awake()` / `set_keep_awake(bool)` via `org.freedesktop.ScreenSaver.Inhibit` / `UnInhibit` over `zbus::blocking::Connection` (with `Drop` cleanup).
4. **`clipboard.rs` (`LinuxClipboard`)**: Implements `venu_core::platform::Clipboard` using `arboard::Clipboard` wrapped in `std::sync::Mutex`, falling back to `wl-paste --no-newline` and `wl-copy` on Wayland when `arboard` fails without focus.
5. **`hotkeys.rs` (`LinuxGlobalHotkeys`)**: Implements `venu_core::platform::GlobalHotkeys` via `org.kde.kglobalaccel` (`doRegister` / `setForeignShortcut` + `globalShortcutPressed` signal listener) with `org.freedesktop.portal.GlobalShortcuts` capability check, degrading gracefully with a descriptive `Err(String)` when the D-Bus session bus, KGlobalAccel, or portal is unavailable.

## Verification & Live Machine Testing
Verified offline using a temporary scratch test harness (`cargo test --offline`) against `venu-core` and the cached crates (`8 passed; 0 failed`):

- **Tested live on this machine**:
  - `LinuxSystemStats::sample()` — `sysinfo` and `nvml-wrapper` both succeeded against live hardware (`cpu=8.2%`, `ram=7.37/15.44 GB`, `gpu=Some(23.0)`).
  - `LinuxToggles::is_dark_mode()` — `kreadconfig6` succeeded against live KDE config (`Some(true)` for `BreezeDark`).
  - Unit tests for `wpctl`/`pactl` output parsing (`audio.rs`), KDE shortcut formatting & bare-key rejection (`hotkeys.rs`), dark/light scheme parsing (`toggles.rs`), and headless construction (`clipboard.rs`).
- **Graceful fallback verified (not live-exercisable inside sandbox)**:
  - `LinuxAudioControl` (`wpctl`/`pactl`), `LinuxClipboard` (`arboard`/`wl-paste`/`wl-copy`), `LinuxToggles::set_keep_awake`, and `LinuxGlobalHotkeys::register` require the host PipeWire socket, Wayland/X11 display, and D-Bus session bus (`/run/user/1000/bus`), which are isolated in the sandbox; all degraded cleanly without panicking.
