# Phase 9 Task: Edge Overlay / Screen-Border Marquee Strips (P9 / G2)

## Goal
Port the Windows Edge Overlay (`venu-src/src/overlay/mod.rs`, `venu-src/src/overlay/d2d_renderer.rs`, `venu-src/src/overlay/win32_window.rs`) to Linux Wayland using 1–4 `Layer::Overlay` (or `Layer::Bottom` when `always_on_top == false`) strips so screen-border marquee text works on KDE Plasma 6 Wayland with zero idle CPU when disabled.

## References to Read First
- `venu-src/src/overlay/mod.rs`
- `venu-src/src/overlay/d2d_renderer.rs`
- `venu-src/src/overlay/win32_window.rs`
- `crates/venu-core/src/config.rs` (`AppConfig`, `EdgeSelection`, `PaddingConfig`, `FontConfig`, `ColorConfig`)
- `crates/venu-platform-linux/src/window.rs` (Wayland `LayerShell`, `CompositorHandler`, `Shm`, `frame_pending` pacing)
- `crates/venu-platform-linux/src/renderer.rs` (`LinuxRenderer`)

## Requirements

1. **Core Edge Layout & Scroll Math (`crates/venu-core/src/edge_overlay.rs`, exported from `venu-core/src/lib.rs`):**
   - Port `Edge` (`Top`, `Bottom`, `Left`, `Right`), strip geometry calculation from `venu-src/src/overlay/mod.rs` (`EdgeSelection`, `PaddingConfig`, `thickness`), and continuous scroll offset math from `venu-src/src/overlay/mod.rs` / `d2d_renderer.rs`.
   - Include unit tests covering strip rects, padding/thickness clamping, disabled state returning empty list, and scroll wrapping.

2. **Linux Wayland Edge Strip Renderer & Manager (`crates/venu-platform-linux/src/edge_overlay.rs`, exported from `lib.rs`):**
   - Implement `render_edge_strip(...)` using `LinuxRenderer` (`tiny-skia` + `cosmic-text`) matching `d2d_renderer.rs`:
     - Repeated scrolling phrase with `phrase_spacing`
     - Vertical rotation for `Edge::Left` and `Edge::Right`
     - Background fill/opacity, text color/gradient, font family/size/bold/italic from `AppConfig`.
   - Implement `EdgeOverlayManager` managing up to 4 Wayland layer-shell surfaces (`Top`, `Right`, `Bottom`, `Left`):
     - Anchor to each edge with margins matching `PaddingConfig` and size matching `thickness`.
     - `KeyboardInteractivity::None` and empty `wl_region` input region when click-through is enabled.
     - Destroy/unmap all strip surfaces when disabled or no edges are selected so idle CPU stays ~0%.
     - Respect per-surface `frame_pending` pacing when active.

3. **Integration (`crates/venu-platform-linux/src/window.rs`):**
   - Wire `EdgeOverlayManager` into `LinuxAppLoop` (sync on config change / output change, tick & redraw on frame callbacks).

4. **Verification & Parity Ledger (`--offline` for cargo):**
   - Add a golden render test in `crates/venu-platform-linux/tests/golden_renders.rs` producing `docs/port/spikes/golden/golden_edge_marquee.png` and verifying rendered pixels.
   - Run `RUSTFLAGS="-D warnings" cargo test --workspace --offline`.
   - Run `RUSTFLAGS="-D warnings" cargo build --release --offline -p venu`.
   - Run `./target/release/venu --smoke-secs 4` and verify `avg_fps < 1.0` and exit code 0.
   - Update `docs/port/parity-ledger.md`: change `MARQUEE-01` from `Limited by Wayland` to `Verified` (with golden render + Wayland strip evidence) and update summary counts/percentages.
   - Write `docs/port/phase9-report.md` with exact observed outputs.
