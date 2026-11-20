# Task: Phase 5a – System Tray (`ksni`), XDG Autostart, `rfd` Dialogs & Plasma Wallpaper Sampling

Working directory: `/home/efe/project/deneme`
Reference files:
- `crates/venu-core/src/platform.rs` (`TrayIcon`, `Autostart`, `FileDialog`)
- `venu-src/src/tray.rs`, `venu-src/src/autostart.rs`, `venu-src/src/gui/filedlg.rs`, `venu-src/src/gui/wallpaper.rs`

## Environment rules
- Always use `--offline` for `cargo` commands (`ksni = "0.3"`, `rfd = "0.15"`, `image = "0.25"` are cached in `~/.cargo`).
- **IMPORTANT (parallel workers):** Do NOT modify `Cargo.toml`, `lib.rs`, or `window.rs`! Only create:
  - `crates/venu-platform-linux/src/tray.rs`
  - `crates/venu-platform-linux/src/autostart.rs`
  - `crates/venu-platform-linux/src/dialogs.rs`
  - `crates/venu-platform-linux/src/wallpaper.rs`
  - `docs/port/phase5a-report.md`

## Steps
1. `tray.rs` (`LinuxTrayIcon` implementing `TrayIcon` via `ksni` StatusNotifierItem):
   - Menu items matching `venu-src/src/tray.rs`: Open/Toggle Notch, Settings, Pin Open, Click-through (checkbox), Reset Controls, Quit.
   - Expose `TrayAction` enum (`OpenNotch`, `OpenSettings`, `TogglePin`, `ToggleClickThrough`, `ResetControls`, `Quit`) and `poll_action(&mut self) -> Option<TrayAction>`.
   - Provide a clean monochrome/accent icon bitmap (generated RGBA32 pixels) so the tray icon renders crisply in Plasma's system tray.
2. `autostart.rs` (`LinuxAutostart` implementing `Autostart`):
   - Manage `~/.config/autostart/venu.desktop` (`Type=Application`, `Exec=<current_exe>`, `X-KDE-autostart-after=panel`).
   - Include unit tests using a temp `XDG_CONFIG_HOME` directory verifying `is_enabled()`, `set_enabled(true)`, and `set_enabled(false)`.
3. `dialogs.rs` (`LinuxFileDialog` implementing `FileDialog` via `rfd::FileDialog`).
4. `wallpaper.rs`:
   - Read active KDE Plasma 6 wallpaper image path from `~/.config/plasma-org.kde.plasma.desktop-appletsrc` (parsing `[Wallpaper][org.kde.image][General] Image=...`, handling `file://` URLs and directory-of-images wallpaper packs cleanly).
   - Port Venu's dominant/accent color extraction and framing preview helpers from `venu-src/src/gui/wallpaper.rs` using `image` crate.
   - Include unit tests parsing a sample `plasma-org.kde.plasma.desktop-appletsrc` snippet and extracting accent colors from a synthetic gradient image.
5. Write `docs/port/phase5a-report.md`.
