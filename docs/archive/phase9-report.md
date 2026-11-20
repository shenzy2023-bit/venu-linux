# Phase 9 Report: Edge Overlay / Screen-Border Marquee Strips (P9 / G2)

## Summary
Ported the Windows Edge Overlay (`venu-src/src/overlay/mod.rs`, `d2d_renderer.rs`, `win32_window.rs`) to `venu-core` and `venu-platform-linux`:

1. **Core Edge Layout & Scroll Math (`crates/venu-core/src/edge_overlay.rs`, exported in `crates/venu-core/src/lib.rs`):**
   - Implemented `Edge` (`Top`, `Right`, `Bottom`, `Left`), `EdgeStripRect`, `EdgeLayoutKey`, `compute_strip_rect`, and `compute_strip_rects`.
   - Enforced safe clamping for `thickness` and `PaddingConfig`, and guaranteed an empty strip list when `overlay_enabled` is `false` or no edges are selected.
   - Implemented `wrap_scroll_offset`, `advance_scroll_offset`, `phrase_unit`, and `repeated_phrase` for continuous forward and reverse marquee scrolling.
   - Added 4 unit tests covering all 4 edge rects, padding/thickness clamping, disabled state returning empty list, and scroll wrapping.

2. **Linux Wayland Edge Strip Renderer & Manager (`crates/venu-platform-linux/src/edge_overlay.rs`, exported in `crates/venu-platform-linux/src/lib.rs`):**
   - Implemented `render_edge_strip(...)` using `LinuxRenderer` (`tiny-skia` + `cosmic-text`):
     - Repeated scrolling phrase with `phrase_spacing`
     - Vertical rotation (`-90°` for `Edge::Left`, `+90°` for `Edge::Right`)
     - Background fill/opacity (`colors.bg_color`), text color (`colors.text_color`), and font family/size/bold/italic from `AppConfig`.
   - Implemented `EdgeOverlayManager` managing 0–4 Wayland `LayerShell` surfaces (`Layer::Overlay` when `always_on_top` is `true`, `Layer::Bottom` when `false`):
     - Anchored to each edge with margins matching `PaddingConfig` and size matching `thickness`.
     - `KeyboardInteractivity::None` and empty `wl_region` input region when `click_through` is enabled.
     - Unmaps and destroys all strip surfaces when disabled or no edges are selected so idle CPU remains ~0%.
     - Respects per-surface `frame_pending` pacing via `wl_surface.frame`.

3. **Integration (`crates/venu-platform-linux/src/window.rs`):**
   - Wired `EdgeOverlayManager` into `LinuxAppLoop` (sync on startup, config reload, output changes, and Wayland `frame` / `configure` / `closed` handlers).

4. **Golden Render & Parity Ledger (`crates/venu-platform-linux/tests/golden_renders.rs`, `docs/port/parity-ledger.md`):**
   - Added `golden_edge_marquee` producing `docs/port/spikes/golden/golden_edge_marquee.png` and verifying background and text pixels.
   - Updated `MARQUEE-01` in `docs/port/parity-ledger.md` from `Limited by Wayland` to `Verified` and updated totals to 42 Verified (80.8%) / 52 total.

## Exact Verification Outputs

### Workspace Tests
Command:
```bash
RUSTFLAGS="-D warnings" cargo test --workspace --offline
```
Result: exit code `0` (`Finished test profile [unoptimized + debuginfo] target(s) in 12.52s`)
- `venu`: 0 unit tests, 0 integration tests (`startup_smoke`)
- `venu-core`: 110 passed; 0 failed; 0 ignored
- `venu-platform-linux` unit tests: 44 passed; 0 failed; 0 ignored
- `venu-platform-linux` `tests/golden_renders.rs`: 9 passed; 0 failed; 0 ignored (including `golden_edge_marquee` -> `docs/port/spikes/golden/golden_edge_marquee.png`)
- `venu-platform-linux` `tests/renderer_smoke.rs`: 6 passed; 0 failed; 0 ignored
- `venu-platform-win`: 0 tests
- Total: **169 passed; 0 failed**

### Release Build
Command:
```bash
RUSTFLAGS="-D warnings" cargo build --release --offline -p venu
```
Result: exit code `0` (`Finished release profile [optimized] target(s) in 15.67s`)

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
venu exited cleanly: frames=2 elapsed=4.05s avg_fps=0.5
```
Exit code: `0`, `avg_fps=0.5 < 1.0`.
