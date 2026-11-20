# Changelog

All notable changes to the Linux port of Venu are documented in this file.

## [v0.6.1-linux.1] - 2026-11-20

Based on upstream Windows Venu `v0.6.1` (`imnakul/venu---Dynamic-Notch-for-Windows`).

### Added
- Native KDE Plasma 6 Wayland port (`crates/venu-platform-linux`, `crates/venu-core`, `crates/venu`) with `wlr-layer-shell` overlay, `ext_background_effect_v1` blur, `tiny-skia` + `cosmic-text` renderer, and `eframe`/`egui` Settings window.
- All 13 notch slides, 9 border effects, split pill, satellite pods, Edge Marquee border strips, and FlashScreen reminders.
- Linux desktop bridges: MPRIS2 media + PipeWire audio bars, `org.freedesktop.Notifications`, UPower battery, `sysinfo`/NVML stats, PipeWire/Plasma quick toggles, `arboard`/`wl-clipboard` clipboard history, `.ics` calendar sync, `ksni` tray icon, XDG autostart, and single-instance control IPC (`venu --toggle`, `venu --click-through`, `venu --settings`).
- Authenticated local webhook (`127.0.0.1:18923` with `0600` bearer token) + `0600` Unix agent socket, POSIX hook scripts (`scripts/notch-hooks/`), and `venu --setup-hooks [--dry-run|--remove]`.
- Multi-provider AI usage store, background `codexbar` poller (`Claude`, `Codex`, `Antigravity`, partial-error handling, 20s timeout, PII exclusion, stale retention), paginated notch cards (`paint_usage`), and Settings `AI Usage` configuration tab (`page_usage.rs`).
- Full English (`EN`) and Turkish (`TR`) localization (`crates/venu-core/src/i18n.rs`) across the notch, tray menu, right-click menu, date/reset countdowns, and all Settings pages.
- Fedora 44 RPM spec (`packaging/linux/venu.spec`), user-space installer (`packaging/linux/install.sh`, `uninstall.sh`), systemd user unit, and GitHub Actions CI + security audit workflow.
- Optional `settings-ui` Cargo feature and release LTO/strip optimizations.

### Security & Hardening
- Unified `0700` private directory enforcement (`runtime_dir`) across `venu-agent.sock`, `venu-webhook.token`, and `venu-control.sock` (including `/tmp/venu-<uid>/` fallback).
- Strict `xdg-open` target validation allowing only `http://`, `https://`, or canonicalized existing local filesystem paths.
- Deterministic `UPDATE_GOLDEN=1` golden render verification without modifying tracked PNGs during normal test runs.
