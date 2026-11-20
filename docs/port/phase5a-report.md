# Phase 5a Report – System Tray, XDG Autostart, `rfd` Dialogs & Plasma Wallpaper Sampling

## Summary of Created Files
- `crates/venu-platform-linux/src/tray.rs`
  - Implemented `LinuxTrayIcon` (`venu_core::platform::TrayIcon`) backed by `ksni` (`0.3`, blocking API) StatusNotifierItem.
  - Added `TrayAction` enum (`OpenNotch`, `OpenSettings`, `TogglePin`, `ToggleClickThrough`, `ResetControls`, `Quit`) and `poll_action(&mut self) -> Option<TrayAction>`.
  - Added menu items matching `venu-src/src/tray.rs`: Open / Toggle Notch, Open Settings, Pin Open (checkmark), Clicks pass through the notch (checkmark), Reset notch controls, separator, and Quit.
  - Added `generate_tray_icon_rgba()` + ARGB32 conversion to produce a crisp 32x32 anti-aliased pill icon with an accent indicator.
- `crates/venu-platform-linux/src/autostart.rs`
  - Implemented `LinuxAutostart` (`venu_core::platform::Autostart`) managing `$XDG_CONFIG_HOME/autostart/venu.desktop` (falling back to `~/.config/autostart/venu.desktop`) with `Type=Application`, `Exec="<current_exe>" --startup`, and `X-KDE-autostart-after=panel`.
  - Added unit test `autostart_roundtrip_with_temp_xdg_config_home` using a temporary `XDG_CONFIG_HOME` directory.
- `crates/venu-platform-linux/src/dialogs.rs`
  - Implemented `LinuxFileDialog` (`venu_core::platform::FileDialog`) using `rfd::FileDialog`, plus `pick_image` and `pick_files` helpers.
  - Added unit tests for construction and extension normalization.
- `crates/venu-platform-linux/src/wallpaper.rs`
  - Implemented KDE Plasma 6 wallpaper discovery (`active_plasma_wallpaper`, `parse_plasma_wallpaper_rc`, `resolve_wallpaper_path`) reading `[Wallpaper][org.kde.image][General] Image=...` from `plasma-org.kde.plasma.desktop-appletsrc`, handling `file://` URLs and wallpaper pack directories (`contents/images/`).
  - Ported `crop_uv` and `load_wallpaper_preview` framing/preview helpers and added `extract_accent_color` / `extract_accent_from_path` using the `image` crate.
  - Added unit tests for `plasma-org.kde.plasma.desktop-appletsrc` parsing, `file://` & pack directory resolution, synthetic gradient accent extraction, and `crop_uv` math.

## Verification
Per the task constraints, `Cargo.toml`, `lib.rs`, and `window.rs` were not modified.
- `cargo check --offline -p venu-platform-linux` and `cargo build --offline -p venu-platform-linux` succeeded.
- Direct `rustc --test` runs against the compiled `target/debug/deps` artifacts passed:
  - `autostart.rs`: 1 passed, 0 failed (`autostart_roundtrip_with_temp_xdg_config_home`).
  - `wallpaper.rs`: 4 passed, 0 failed (`parses_plasma_appletsrc_image_entry`, `resolves_file_url_and_wallpaper_pack_directory`, `extracts_accent_from_synthetic_gradient_image`, `crop_uv_centers_overflow_with_half_focus`).
- `tray.rs` and `dialogs.rs` were verified against the cached `ksni-0.3.7` and `rfd-0.15.4` sources in `~/.cargo/registry/src/`, and await Cargo wiring to compile within `venu-platform-linux`.

## Integration Notes (for coordinator)
When wiring Phase 5a into `crates/venu-platform-linux`:
1. Add to `crates/venu-platform-linux/Cargo.toml`:
   - `ksni = { version = "0.3", features = ["blocking"] }`
   - `rfd = "0.15"`
2. Export `pub mod autostart; pub mod dialogs; pub mod tray; pub mod wallpaper;` in `crates/venu-platform-linux/src/lib.rs` and replace the stub `LinuxTrayIcon`, `LinuxAutostart`, and `LinuxFileDialog` structs with re-exports from those modules.
