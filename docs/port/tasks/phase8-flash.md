# Phase 8 Task: FlashScreen Overlay Port (P8 / G1)

## Goal
Port the Windows FlashScreen overlay (`venu-src/src/flash/mod.rs`, `venu-src/src/flash/renderer.rs`, `venu-src/src/flash/window.rs`) to Linux Wayland with full feature, animation, and visual parity, zero idle CPU overhead, and working cross-process "Preview a flash now" from Settings.

## References to Read First
- `venu-src/src/flash/mod.rs`
- `venu-src/src/flash/renderer.rs` (read all animation styles, layout variants `FlashLayout`, content variants `FlashContent`, background styles `FlashBackground`, font/color/gradient/image sizing)
- `venu-src/src/flash/window.rs`
- `crates/venu-core/src/config.rs` (`FlashConfig`, `FlashAnim`, `FlashBackground`, `FlashContent`, `FlashLayout`)
- `crates/venu-platform-linux/src/window.rs` (Wayland `LayerShell`, `CompositorHandler`, `Shm`, `frame_pending` pacing)
- `crates/venu-platform-linux/src/renderer.rs` (`LinuxRenderer`)
- `crates/venu-platform-linux/src/gui/mod.rs` (search `FLASH_PREVIEW_REQUESTED` around line 2565)

## Requirements

1. **Core Timing, Rotation & Animation Math (`crates/venu-core/src/flash.rs`, exported from `venu-core/src/lib.rs`):**
   - Port `FlashManager` timing state machine into pure Rust `FlashClock` / `FlashState` (no OS calls):
     - `tick(&mut self, cfg: &FlashConfig, preview_requested: bool, dt: f32) -> Option<FlashFrameState>`
     - `FlashFrameState { elapsed: f32, turn: u32, phase: FlashPhase, anim_progress: ... }`
     - Exact behavior from `venu-src/src/flash/mod.rs`:
       - Master switch `cfg.enabled == false` does not schedule, EXCEPT an active flash (e.g. preview) finishes its full `safe_duration() + safe_anim_secs()` before hiding.
       - Shortening `safe_interval()` clamps existing countdown.
       - `turn` increments by 1 per flash and indexes rotating texts/images/colors uniformly.
   - Port `phase_of`, `ease_out`, `ease_in`, `draw_params` (all `FlashAnim` variants from `venu-src/src/flash/renderer.rs`).
   - Add thorough unit tests in `crates/venu-core/src/flash.rs`.

2. **Linux Wayland Flash Renderer & Overlay (`crates/venu-platform-linux/src/flash.rs`, exported from `lib.rs`):**
   - Implement `FlashRenderer` using `LinuxRenderer` (`tiny-skia` + `cosmic-text` + `image` crate) supporting:
     - All `FlashContent` modes (Text, Image, Text+Image) and `FlashLayout` arrangements
     - All `FlashBackground` modes (None/Transparent, Solid, Glass/Blurred-tint, Gradient) with `BG_RADIUS = 28.0` and `BLOCK_GAP = 32.0`
     - Image loading, caching, and aspect-preserving scaling
     - Transform + opacity modulation per `DrawParams`
     - Pure function `render_flash_frame(renderer: &mut LinuxRenderer, cfg: &FlashConfig, state: &FlashFrameState, width: u32, height: u32)` so tests can render offscreen PNGs cleanly.
   - Implement Wayland `FlashSurface` managing an on-demand `Layer::Overlay` surface on the same `LayerShell` / `WlOutput`:
     - `KeyboardInteractivity::None`
     - Empty `wl_region` for `set_input_region` (100% click-through)
     - Surface is created/mapped only when a flash starts and unmapped/hidden (`attach(None)` / destroyed) when a flash finishes so idle CPU remains ~0%.
     - Respects `frame_pending` pacing while animating at monitor refresh rate.

3. **Integration with `window.rs` & Settings Preview (`gui/mod.rs`):**
   - Wire `FlashSurface` / `FlashClock` into `LinuxAppLoop` in `crates/venu-platform-linux/src/window.rs`.
   - Implement cross-process preview trigger (`request_flash_preview()` / `consume_flash_preview()`):
     - In addition to the in-process atomic `FLASH_PREVIEW_REQUESTED`, write/touch `$XDG_RUNTIME_DIR/venu-flash-preview` (fallback `/tmp/venu-flash-preview-<uid>`).
     - `LinuxAppLoop` polls/consumes that signal file (and atomic) so clicking `"⚡ Preview a flash now"` in `venu --settings` triggers a flash on the running overlay immediately.

4. **Verification & Parity Ledger (`--offline` for cargo):**
   - Add a golden render test generating `docs/port/spikes/golden/golden_flash_center.png` (mid-hold frame with text + card) and asserting non-empty rendered pixels.
   - Run `RUSTFLAGS="-D warnings" cargo test --workspace --offline`.
   - Run `RUSTFLAGS="-D warnings" cargo build --release --offline -p venu`.
   - Run `./target/release/venu --smoke-secs 4` and verify `avg_fps` at idle stays `< 1.0` and exit code is 0.
   - Update `docs/port/parity-ledger.md` to add `FLASH-01` and update totals accurately.
   - Write `docs/port/phase8-report.md` with exact observed outputs.
