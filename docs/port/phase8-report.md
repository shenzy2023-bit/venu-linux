# Phase 8 Report: FlashScreen Overlay Port (P8 / G1)

## Summary
Ported the Windows FlashScreen overlay (`venu-src/src/flash/mod.rs`, `renderer.rs`, `window.rs`) to `venu-core` and `venu-platform-linux`:

1. **Core Timing, Rotation & Animation Math (`crates/venu-core/src/flash.rs`, exported in `crates/venu-core/src/lib.rs`):**
   - Implemented `FlashClock`, `FlashFrameState`, `FlashPhase`, `FlashState`, and `DrawParams`.
   - Preserved exact Windows `FlashManager` semantics:
     - `cfg.enabled == false` does not schedule, while active flashes (including previews) complete their full `safe_duration() + safe_anim_secs()` before hiding.
     - Shortening `safe_interval()` clamps an active countdown.
     - `turn` increments by 1 per flash and rotates texts, images, and colors uniformly.
   - Ported `phase_of`, `ease_out`, `ease_in`, and `draw_params` for all `FlashAnim` variants (`ZoomCenter`, `SlideLeftToRight`, `SlideRightToLeft`, `Fade`).

2. **Linux Flash Renderer & On-Demand Wayland Overlay (`crates/venu-platform-linux/src/flash.rs`, exported in `crates/venu-platform-linux/src/lib.rs`):**
   - Implemented `FlashRenderer` and pure `render_flash_frame(renderer, cfg, state, width, height)` using `tiny-skia`, `cosmic-text`, and `image` crate:
     - Supports `FlashContent::{Text, Image, Both}` and `FlashLayout::{TextTop, TextBottom, TextLeft, TextRight}` with `BG_RADIUS = 28.0` and `BLOCK_GAP = 32.0`.
     - Supports `FlashBackground::{Transparent, White, Dark, Frosted, Blur}`.
     - Supports image decoding, caching, and aspect-preserving contain-fit scaling.
     - Supports `gradient_text`, diagonal `shine` sweep, and whole-block transform/opacity modulation per `DrawParams`.
   - Implemented `FlashSurface` managing an on-demand `Layer::Overlay` surface:
     - `KeyboardInteractivity::None` and empty `wl_region` input region (100% click-through).
     - Created/mapped only when a flash starts and unmapped/destroyed (`attach(None)` + `commit()`) when it finishes.
     - Respects `frame_pending` pacing via `wl_surface.frame`.

3. **Integration & Cross-Process Preview (`crates/venu-platform-linux/src/window.rs`, `crates/venu-platform-linux/src/gui/mod.rs`):**
   - Wired `FlashClock` and `FlashSurface` into `LinuxAppLoop` with an `inotify`-backed `venu-flash-wake` watcher thread so idle CPU stays at ~0%.
   - Implemented `request_flash_preview()` and `consume_flash_preview()` using both `FLASH_PREVIEW_REQUESTED` and `$XDG_RUNTIME_DIR/venu-flash-preview` (fallback `/tmp/venu-flash-preview-<uid>`), wired into `"⚡ Preview a flash now"` in `gui/mod.rs`.

4. **Parity Ledger (`docs/port/parity-ledger.md`):**
   - Added `FLASH-01` (`Verified`) and updated totals to 52 tracked features (41 Verified / 78.8%).

## Exact Verification Outputs

### Workspace Tests
Command:
```bash
RUSTFLAGS="-D warnings" cargo test --workspace --offline
```
Result: exit code `0`
- `venu`: 0 unit tests, 0 integration tests (`startup_smoke`)
- `venu-core`: 106 passed; 0 failed; 0 ignored
- `venu-platform-linux` unit tests: 43 passed; 0 failed; 0 ignored
- `venu-platform-linux` `tests/golden_renders.rs`: 8 passed; 0 failed; 0 ignored (including `golden_flash_center` -> `docs/port/spikes/golden/golden_flash_center.png`)
- `venu-platform-linux` `tests/renderer_smoke.rs`: 6 passed; 0 failed; 0 ignored
- `venu-platform-win`: 0 tests
- Total: **163 passed; 0 failed**

### Release Build
Command:
```bash
RUSTFLAGS="-D warnings" cargo build --release --offline -p venu
```
Result: exit code `0` (`Finished release profile [optimized] target(s) in 15.68s`)

### Smoke Run (4s)
Command:
```bash
./target/release/venu --smoke-secs 4
```
Output:
```text
venu 0.6.1 (platform: linux-wayland)
[venu-hotkeys] failed to register shortcut 0: global hotkeys unavailable (KGlobalAccel.doRegister unavailable: org.freedesktop.DBus.Error.UnknownMethod: No such method 'doRegister' in interface 'org.kde.KGlobalAccel' at object path '/kglobalaccel' (signature '(ssss)'); org.freedesktop.portal.GlobalShortcuts (v2) requires an interactive portal session; configure shortcuts in your desktop environment or run under KDE KGlobalAccel)
[venu-hotkeys] failed to register shortcut 1: global hotkeys unavailable (KGlobalAccel.doRegister unavailable: org.freedesktop.DBus.Error.UnknownMethod: No such method 'doRegister' in interface 'org.kde.KGlobalAccel' at object path '/kglobalaccel' (signature '(ssss)'); org.freedesktop.portal.GlobalShortcuts (v2) requires an interactive portal session; configure shortcuts in your desktop environment or run under KDE KGlobalAccel)
venu exited cleanly: frames=2 elapsed=4.04s avg_fps=0.5
```
Exit code: `0`, `avg_fps=0.5 < 1.0`.
