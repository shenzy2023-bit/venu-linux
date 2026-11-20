# Phase 2a Report: `Renderer2D` Trait & Linux `tiny-skia` / `cosmic-text` Renderer

## Summary
- Extended `crates/venu-core/src/platform.rs` with full 2D rendering primitives (`PathCmd`, `Brush`, `StrokeStyle`, `TextAlign`, `TextVAlign`, `FontWeight`, `TextStyle`, `ImageId`, `ImageData`) and expanded `Renderer2D` with frame lifecycle, rect/rounded-rect/ellipse/line/path fill and stroke, image upload/eviction/drawing, clip rect/path stacks, group opacity layers, affine transforms, and text measurement/rendering.
- Added `NotchShape::to_path_cmds(&self) -> Vec<PathCmd>` in `crates/venu-core/src/notch/geom.rs`.
- Embedded `PlusJakartaSans.ttf` and `NotoSansDevanagari.ttf` from `crates/venu-platform-linux/assets/fonts/` via `include_bytes!`.
- Implemented `LinuxRenderer` in `crates/venu-platform-linux/src/renderer.rs` using `tiny-skia` and `cosmic-text` (with `image` PNG export and `ARGB8888` Wayland `wl_shm` pixel export), and wired it into `LinuxPlatform` in `crates/venu-platform-linux/src/lib.rs`.
- Added unit and visual smoke tests in `crates/venu-platform-linux/tests/renderer_smoke.rs`, generating `docs/port/spikes/phase2-renderer-smoke.png`.

## Verification
- `cargo test --workspace --offline`: 96 `venu-core` unit tests + 6 `venu-platform-linux` renderer smoke tests passed (0 failed, 0 warnings).
- `RUSTFLAGS="-D warnings" cargo check --workspace --offline`: passed with 0 warnings.
