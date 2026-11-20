# Phase 1 Report

## 1. Crate Layout

The workspace (`Cargo.toml`, resolver = `"2"`) consists of four crates:

- **`crates/venu-core`** (`venu-core` v0.6.1): Platform-independent core logic, state machine, geometry, animations, configuration, and platform abstraction traits.
  - Modules: `config`, `font_families`, `launch`, `notch` (`anim`, `calendar`, `effects`, `geom`, `keys`, `layout`, `menu`, `notify`, `shelf`, `state`, `theme`, `timer`), `platform`, `startup_log`, `stats_math`.
- **`crates/venu-platform-win`** (`venu-platform-win` v0.6.1): Windows platform implementation (`win32_window`, `d2d_renderer`, `autostart`, `fonts`, `gui`, `flash`, `native_notifications`, `notch`, `stats`, `tray`).
- **`crates/venu-platform-linux`** (`venu-platform-linux` v0.6.1): Linux platform backend (`src/lib.rs`).
- **`crates/venu`** (`venu` v0.6.1): Binary entrypoint (`src/main.rs`) and Windows integration test (`tests/startup_smoke.rs`, gated with `#![cfg(target_os = "windows")]`).

## 2. `Platform` Trait Summary

Defined in `crates/venu-core/src/platform.rs`, `Platform` is the top-level bundle combining all OS-specific capabilities via associated types and accessor methods:

| Associated Type | Trait | Accessor | Responsibility |
|---|---|---|---|
| `Window` | `OverlayWindow` | `window(&mut self)` | Overlay bounds, click-through, capture exclusion, visibility, monitor work area, cursor position, fullscreen check |
| `Renderer` | `Renderer2D` | `renderer(&mut self)` | 2D vector/text frame rendering (`begin_frame`, `clear`, `fill_rounded_rect`, `stroke_rounded_rect`, `draw_text`, `end_frame`) |
| `Media` | `MediaProvider` | `media(&mut self)` | Media session snapshot and transport controls (`play_pause`, `next_track`, `prev_track`) |
| `Notifications` | `NotificationProvider` | `notifications(&mut self)` | Native OS notification listener enablement, toast duration, polling |
| `Audio` | `AudioControl` | `audio(&mut self)` | System volume percentage and mute state |
| `Power` | `PowerProvider` | `power(&mut self)` | AC/battery power state (`PowerState`) |
| `Stats` | `SystemStats` | `stats(&mut self)` | CPU, RAM, and GPU utilization snapshot (`StatsSnapshot`) |
| `Tray` | `TrayIcon` | `tray(&mut self)` | System tray visibility, tooltip, and event polling |
| `AutostartImpl` | `Autostart` | `autostart(&mut self)` | OS login autostart status and toggling |
| `Dialogs` | `FileDialog` | `dialogs(&self)` | Native file and folder picker dialogs |
| `ClipboardImpl` | `Clipboard` | `clipboard(&mut self)` | System clipboard text read/write |
| `Hotkeys` | `GlobalHotkeys` | `hotkeys(&mut self)` | Global keyboard shortcut registration and trigger polling |
| — | — | `name(&self) -> &'static str` | Platform identifier |

## 3. Fixes Applied in Phase 1c

- `crates/venu-core/src/notch/shelf.rs`:
  - Cast `Box::new(NoopWatcher) as Box<dyn FolderWatcher>` in `map_or_else` to resolve `E0308` type mismatch.
  - Updated `display_name` to split on both `/` and `\` and detect bare Windows drive roots (`C:\`), so Windows-style path tests pass on POSIX hosts as well as Windows.
- `crates/venu-core/src/startup_log.rs` & `crates/venu-core/src/stats_math.rs`:
  - Promoted `sanitize_diagnostic` and `stats_math` API items from private / `pub(crate)` to `pub` so they are exported by `venu-core` and produce zero `dead_code` warnings.

## 4. Verification & Exact Outputs

### `cargo test -p venu-core --offline`
- Exit code: `0`
- Unit tests: `96 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`
- Doc-tests (`venu_core`): `0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`

### `cargo test -p venu --offline`
- Exit code: `0`
- Unit tests (`src/main.rs`): `0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`
- Integration tests (`tests/startup_smoke.rs`): `0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out` (gated behind `#![cfg(target_os = "windows")]`)

### `cargo check --workspace --offline`
- Exit code: `0`
- All 4 workspace crates (`venu-core`, `venu-platform-linux`, `venu-platform-win`, `venu`) checked with 0 errors and 0 warnings.
- `RUSTFLAGS="-D warnings" cargo check --workspace --offline` also exited with code `0`.

### `cargo clippy -p venu-core -p venu-platform-linux -p venu --offline -- -D warnings`
- Exit code: `101`
- Exact output:
```text
error: no such command: `clippy`

help: view all installed commands with `cargo --list`
help: find a package to install `clippy` with `cargo search cargo-clippy`
```
