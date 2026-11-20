# Task: Phase 5 Merge – Wire Settings GUI, Tray (`ksni`), Autostart, `rfd` Dialogs & Wallpaper Sampling

Working directory: `/home/efe/project/deneme`
Modules to wire (already created in `crates/venu-platform-linux/src/`):
- `tray.rs` (`LinuxTrayIcon`, `TrayAction`)
- `autostart.rs` (`LinuxAutostart`)
- `dialogs.rs` (`LinuxFileDialog`)
- `wallpaper.rs` (Plasma 6 wallpaper discovery & accent extraction)
- `gui/` (`open_settings_window`, `wake_settings_window`, all `egui`/`eframe` settings pages)

## Environment rules
- Always use `--offline` for `cargo` commands.
- Keep `RUSTFLAGS="-D warnings"` clean (0 warnings).

## Steps
1. Update `crates/venu-platform-linux/Cargo.toml`:
   - Add `ksni = { version = "0.3", features = ["blocking"] }`, `rfd = "0.15"`, `eframe = "0.29"`, `egui = "0.29"`, `parking_lot = "0.12"`, `serde_json = "1.0"`.
2. Update `crates/venu-platform-linux/src/lib.rs`:
   - Export `pub mod autostart; pub mod dialogs; pub mod gui; pub mod tray; pub mod wallpaper;`.
   - Wire `LinuxTrayIcon`, `LinuxAutostart`, and `LinuxFileDialog` into `LinuxPlatform` (removing the old `Stub*` types).
3. Update `crates/venu-platform-linux/src/window.rs` & `crates/venu/src/main.rs`:
   - Initialize `LinuxTrayIcon` inside `LinuxAppLoop` (respecting `cfg.notch.show_tray_icon` or always available via tray) and dispatch `TrayAction::{OpenNotch, OpenSettings, TogglePin, ToggleClickThrough, ResetControls, Quit}` on each tick.
   - Connect menu "Settings" action and tray `OpenSettings` to `gui::open_settings_window(shared_cfg, dirty_flag)` (spawning on a dedicated thread or waking existing window; note: on Wayland/eframe, `eframe::run_native` can run in a separate process `--settings` or thread; if `winit`/`eframe` requires main thread on Linux, spawning `std::env::current_exe()` with `--settings` and passing config via `AppConfig` on disk + file/mtime/SIGUSR1 or polling `config.json` mtime is rock-solid and avoids Wayland dual-event-loop issues! Choose whichever compiles and works cleanly without main-thread `winit` panics, and document it).
   - Add `--settings` flag to `crates/venu/src/main.rs` so Settings can also be launched directly (and supports `--smoke-secs` for testing if desired).
   - Reload `AppConfig` cleanly when `dirty` flag or config file mtime updates.
   - Wire `wallpaper::active_plasma_wallpaper()` / `extract_accent_from_path()` when adaptive wallpaper accent is enabled.
4. Verify:
   - `RUSTFLAGS="-D warnings" cargo check --workspace --offline` passes with 0 warnings.
   - `cargo test --workspace --offline` passes (all `venu-core` + `venu-platform-linux` tests).
   - `cargo run -p venu --offline -- --smoke-secs 3` passes cleanly with exit code 0.
5. Write `docs/port/phase5-merge-report.md` with exact command outputs.
