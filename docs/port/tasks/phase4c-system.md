# Task: Phase 4c – Audio, Stats (NVML), Quick Toggles, Clipboard, Global Hotkeys

Working directory: `/home/efe/project/deneme`
Reference files:
- `crates/venu-core/src/platform.rs` (`AudioControl`, `SystemStats`, `StatsSnapshot`, `Clipboard`, `GlobalHotkeys`)
- `venu-src/src/stats.rs`, `venu-src/src/notch/audio.rs`, `venu-src/src/notch/toggles.rs`, `venu-src/src/notch/clipboard.rs`, `venu-src/src/notch/keys.rs`

## Environment rules
- Always use `--offline` for `cargo` commands.
- **IMPORTANT (parallel workers):** Do NOT modify `Cargo.toml`, `lib.rs`, or `window.rs`! Only create:
  - `crates/venu-platform-linux/src/audio.rs`
  - `crates/venu-platform-linux/src/stats.rs`
  - `crates/venu-platform-linux/src/toggles.rs`
  - `crates/venu-platform-linux/src/clipboard.rs`
  - `crates/venu-platform-linux/src/hotkeys.rs`
  - `docs/port/phase4c-report.md`
- Cached crates available: `sysinfo = "0.33"`, `nvml-wrapper = "0.10"`, `arboard = "3"`, `zbus = "5.19"`, `notify = "7"`.

## Steps
1. `audio.rs` (`LinuxAudioControl` implementing `AudioControl`):
   - Control default sink volume & mute via `wpctl` (`@DEFAULT_AUDIO_SINK@`) with `pactl` fallback; also expose `mic_muted()` / `set_mic_muted(bool)` via `@DEFAULT_AUDIO_SOURCE@` for Quick Toggles.
2. `stats.rs` (`LinuxSystemStats` implementing `SystemStats`):
   - Use `sysinfo` for global CPU% and physical RAM used/total GB.
   - Use `nvml-wrapper` (`Nvml::init()`) for NVIDIA GPU utilization (`device_by_index(0)?.utilization_rates()?.gpu`), falling back cleanly to `None` if NVML is unavailable.
3. `toggles.rs` (`LinuxToggles`):
   - Dark mode get/set via `kreadconfig6 --group General --key ColorScheme` and `plasma-apply-colorscheme` (`BreezeDark` / `BreezeLight`).
   - Keep-awake via `org.freedesktop.ScreenSaver.Inhibit` / `UnInhibit` over `zbus`.
4. `clipboard.rs` (`LinuxClipboard` implementing `Clipboard`):
   - Implement using `arboard::Clipboard` (or `wl-copy`/`wl-paste` fallback on Wayland if `arboard` fails without focus).
5. `hotkeys.rs` (`LinuxGlobalHotkeys` implementing `GlobalHotkeys`):
   - Register/listen via `org.kde.kglobalaccel` D-Bus or `org.freedesktop.portal.GlobalShortcuts`, degrading gracefully with a clear error message if unavailable.
6. Write `docs/port/phase4c-report.md` noting exact `Cargo.toml` dependencies used and which parts were tested against the live machine.
