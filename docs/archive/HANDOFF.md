# Port Architecture History & Handoff Notes

Historical phase summary for the Fedora / KDE Plasma 6 Wayland port.

## Role & Verification Gate
Verify outputs via `cargo test --workspace --offline` and inspect notch-only golden crops.

## Completed Phases
- **Phase 0:** Early Wayland prototype spikes (removed after integration) and [ADR-001](adr-001-shell-type.md) (Rust `wlr-layer-shell` + `ext_background_effect_v1` blur).
- **Phase 1:** Cargo workspace split (`crates/venu-core`, `crates/venu-platform-win`, `crates/venu-platform-linux`, `crates/venu`), `docs/port/inventory.md`, `docs/port/parity-ledger.md`.
- **Phase 2:** Full `Renderer2D` trait + `LinuxRenderer` (`tiny-skia` + `cosmic-text` + bundled fonts) + full `paint.rs` & `paint_panels.rs` ported into `venu-core`. 7 golden PNG renders in `docs/port/spikes/golden/`.
- **Phase 3:**
  - Phase 3a: Segoe PUA glyphs replaced with crisp vector icons (`crates/venu-core/src/notch/icons.rs`), verified visually in `golden_toggles_expanded.png` and `golden_context_menu.png`.
  - Phase 3b: Live Wayland layer-shell overlay & input loop (`crates/venu-platform-linux/src/window.rs`, `fullscreen.rs`), verified with `cargo run -p venu --offline -- --smoke-secs 3` (102 core tests + 15 linux tests passing, 0 warnings).

## Pre-cached Cargo dependencies
All Phase 4 & 5 crates are already cached in `~/.cargo` (`sysinfo`, `ksni`, `rfd`, `notify`, `arboard`, `ureq`, `nvml-wrapper`, `eframe`, `egui`, `zbus`, `smithay-client-toolkit`, `tiny-skia`, `cosmic-text`, `image`). Workers MUST use `--offline` with `cargo`.

## Interrupted right here: Phase 4
After Phase 3, Phase 4 was split into three tracks:
1. Media (`crates/venu-platform-linux/src/media.rs`)
2. Notifications, power, webhook, hooks (`notifications.rs`, `power.rs`, `webhook.rs`, `scripts/notch-hooks/*.sh`)
3. Audio, stats, toggles, clipboard, hotkeys (`audio.rs`, `stats.rs`, `toggles.rs`, `clipboard.rs`, `hotkeys.rs`)

**Resumption sequence (completed in later phases):**
1. Check existing files under `crates/venu-platform-linux/src/`.
2. Complete any unfinished modules.
3. Wire all modules into `crates/venu-platform-linux/Cargo.toml`, `lib.rs`, and `window` (plus `venu-core` data feeds), then run `cargo test --workspace --offline` and live D-Bus verification.
4. Continue with **Phase 5** (Settings `egui` window + `rfd` + `ksni` tray + autostart + wallpaper color sampling), **Phase 6** (hardening: security audit, 1h soak), and **Phase 7** (RPM/systemd packaging + `docs/port/parity-ledger.md` completion).

## Environment rules
- `export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"` if fetching anything; otherwise use `--offline`.
- No `sudo`. Never save full-screen user captures; use `backdrop` and crop.
