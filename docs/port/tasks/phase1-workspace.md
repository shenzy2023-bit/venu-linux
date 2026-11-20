# Task: Phase 1b – Cargo Workspace Split & `venu-core` Extraction (Behavior-Preserving)

Working directory: `/home/efe/project/deneme`
Reference source: `/home/efe/project/deneme/venu-src` (DO NOT delete or corrupt `venu-src`; copy/adapt into the workspace).

## Environment Rules
- Cargo needs `export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"` (sandbox proxy CA). Never disable TLS verification.
- No sudo. Keep MIT `LICENSE` (copy from `venu-src/LICENSE` with original copyright).

## Goal
Create the Cargo workspace at `/home/efe/project/deneme/` without changing any core logic:
- `Cargo.toml` (workspace with members: `crates/venu-core`, `crates/venu-platform-win`, `crates/venu-platform-linux`, `crates/venu`)
- Initialize `git` at `/home/efe/project/deneme/` if not already initialized, with a clean `.gitignore` (ignoring `target/`, `venu-src/target/`, `spikes/layer-notch/target/`, `/tmp/`).

## Steps
1. Inspect `venu-src/Cargo.toml`, `venu-src/src/main.rs`, `venu-src/src/config.rs`, `venu-src/src/notch/mod.rs`, and the portable modules (`anim.rs`, `state.rs`, `geom.rs`, `layout.rs`, `timer.rs`, `calendar.rs`, `stats_math.rs`, `effects.rs`, `theme.rs`, `keys.rs`, `menu.rs`, `notify.rs`, `shelf.rs`, `font_families.rs`, `startup_log.rs`, `launch.rs`).
2. Create `crates/venu-core`:
   - Move/copy all platform-independent logic, data structures, config, math, state machine, geometry, animations, theme tokens, and pure logic of `notify`, `shelf`, `calendar`, `effects` into `venu-core`.
   - Note: files like `geom.rs`, `effects.rs`, `theme.rs`, `notify.rs`, `calendar.rs`, `shelf.rs` have minor `windows::` imports (e.g., `D2D1_COLOR_F` or `Win32` helpers). Decouple those cleanly in `venu-core` using plain Rust structs (`Rgba`, `Rect`, `Point`, `Platform` trait) without changing any math, constants, timings, or behavior!
   - Define `crates/venu-core/src/platform.rs` containing the `Platform` trait(s) for: Window/Overlay, Renderer2D, MediaProvider, NotificationProvider, AudioControl, PowerProvider, SystemStats, TrayIcon, Autostart, FileDialog, Clipboard, GlobalHotkeys.
3. Create `crates/venu-platform-win`:
   - House the original Windows-specific files (`overlay/`, `flash/`, `native_notifications.rs`, `tray.rs`, `autostart.rs`, `stats.rs`, `notch/window.rs`, `notch/surface.rs`, `notch/paint*.rs`, `notch/text.rs`, `notch/backdrop.rs`, `notch/hook.rs`, `notch/media.rs`, `notch/audio.rs`, `notch/battery.rs`, `notch/toggles.rs`, `notch/clipboard.rs`, `gui/`) behind `#[cfg(target_os = "windows")]` so Linux builds don't pull `windows` crate, while keeping Windows sources intact for reference.
4. Create `crates/venu-platform-linux`:
   - Minimal stub implementing `Platform` trait(s) cleanly so the workspace compiles on Linux (`cargo check --workspace` passes with 0 errors).
5. Create `crates/venu`:
   - Binary crate wiring `venu-core` + `#[cfg(target_os = "linux")] venu-platform-linux` (and `#[cfg(target_os = "windows")] venu-platform-win`).
   - Port unit tests and `venu-src/tests/startup_smoke.rs` into `venu-core` / `venu` tests.
6. Verify:
   - `export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"`
   - `cargo test -p venu-core` passes!
   - `cargo check --workspace` passes with zero errors!
   - `cargo clippy -p venu-core -p venu-platform-linux -p venu -- -D warnings` (or document any remaining warnings in `venu-core` copied verbatim from `venu-src` if needed, aiming for clean build).
7. Write a brief summary to `docs/port/phase1-report.md` listing the exact crate layout, `Platform` trait methods, and command outputs.

## Acceptance
- `cargo test -p venu-core` and `cargo check --workspace` pass on this Fedora Linux machine.
- Core math (`anim`, `geom`, `stats_math`, `timer`, `config`, `state`, `layout`) is 100% preserved from `venu-src`.
- Do NOT touch `spikes/` or `venu-src/`.
