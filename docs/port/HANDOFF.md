# HANDOFF (Updated): Venu → Fedora KDE Plasma 6 port

Read this first. Run as **Gemini 4 Hydrogen Medium** (use High only for hard decisions).

## Your role
Orchestrate, verify, and gate. Delegate code to workers (`agy -p "..." --model gemini-4-hydrogen-medium --add-dir /home/efe/project/deneme`) and verify outputs yourself (`cargo test --workspace --offline`, inspect images). Never use Claude/Opus/Sonnet or Argon. Use `codex` CLI for second reviews.

## Completed so far (verified)
- **Phase 0:** Spikes in `spikes/layer-notch`, [ADR-001](file:///home/efe/project/deneme/docs/port/adr-001-shell-type.md) (Rust `wlr-layer-shell` + `ext_background_effect_v1` blur).
- **Phase 1:** Cargo workspace split (`crates/venu-core`, `crates/venu-platform-win`, `crates/venu-platform-linux`, `crates/venu`), `docs/port/inventory.md`, `docs/port/parity-ledger.md`.
- **Phase 2:** Full `Renderer2D` trait + `LinuxRenderer` (`tiny-skia` + `cosmic-text` + bundled fonts) + full `paint.rs` & `paint_panels.rs` ported into `venu-core`. 7 golden PNG renders in `docs/port/spikes/golden/`.
- **Phase 3:**
  - Phase 3a: Segoe PUA glyphs replaced with crisp vector icons (`crates/venu-core/src/notch/icons.rs`), verified visually in `golden_toggles_expanded.png` and `golden_context_menu.png`.
  - Phase 3b: Live Wayland layer-shell overlay & input loop (`crates/venu-platform-linux/src/window.rs`, `fullscreen.rs`), verified with `cargo run -p venu --offline -- --smoke-secs 3` (102 core tests + 15 linux tests passing, 0 warnings).

## Pre-cached Cargo dependencies
All Phase 4 & 5 crates are already cached in `~/.cargo` (`sysinfo`, `ksni`, `rfd`, `notify`, `arboard`, `ureq`, `nvml-wrapper`, `eframe`, `egui`, `zbus`, `smithay-client-toolkit`, `tiny-skia`, `cosmic-text`, `image`). Workers MUST use `--offline` with `cargo`.

## Interrupted right here: Phase 4 (3 parallel workers)
The user shut down the PC right after launching 3 parallel Phase 4 workers:
1. `docs/port/tasks/phase4a-media.md` -> `crates/venu-platform-linux/src/media.rs`
2. `docs/port/tasks/phase4b-notify-power.md` -> `notifications.rs`, `power.rs`, `webhook.rs`, `scripts/notch-hooks/*.sh`
3. `docs/port/tasks/phase4c-system.md` -> `audio.rs`, `stats.rs`, `toggles.rs`, `clipboard.rs`, `hotkeys.rs`

**First action when resuming:**
1. Check which of those files exist/are complete (`ls -la crates/venu-platform-linux/src/ docs/port/phase4*.md`).
2. Re-dispatch any incomplete Phase 4a/4b/4c worker (or complete missing parts).
3. Run a Phase 4 merge worker to wire all modules into `crates/venu-platform-linux/Cargo.toml`, `lib.rs`, and `window.rs` (plus `venu-core` data feeds), then run `cargo test --workspace --offline` and live D-Bus verification.
4. Continue with **Phase 5** (Settings `egui` window + `rfd` + `ksni` tray + autostart + wallpaper color sampling), **Phase 6** (hardening: `codex` review, security audit, 1h soak), and **Phase 7** (RPM/systemd packaging + `docs/port/parity-ledger.md` completion).

## Environment rules
- `export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"` if fetching anything; otherwise use `--offline`.
- No `sudo`. Never save full-screen user captures; use `backdrop` and crop.
