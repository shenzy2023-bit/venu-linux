# Task: Phase 2a – Full `Renderer2D` Trait + `tiny-skia` & `cosmic-text` Linux Renderer

Working directory: `/home/efe/project/deneme`
Reference files:
- `crates/venu-core/src/platform.rs`
- `venu-src/src/notch/paint.rs` (check what drawing primitives & text styles are used)
- `venu-src/src/notch/paint_panels.rs`
- `venu-src/src/notch/text.rs`
- `venu-src/src/notch/geom.rs`
- `venu-src/PlusJakartaSans.ttf`, `venu-src/NotoSansDevanagari.ttf` (bundled fonts)

## Environment rules
- Cargo needs `export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"` (for fetching `tiny-skia`, `cosmic-text`, `image` if not cached). Never disable TLS verification.
- Keep `crates/venu-platform-win` compiling on `cfg(windows)` or keep any shared trait changes minimal/clean (note: `venu-platform-win` is gated with `#![cfg(target_os = "windows")]` at crate root, so Linux `cargo check --workspace` checks `venu-core`, `venu-platform-linux`, `venu`).

## Steps
1. Extend `crates/venu-core/src/platform.rs` with rich 2D rendering types needed to port `paint.rs` and `paint_panels.rs` with 1:1 fidelity:
   - `PathCmd`: `MoveTo(f32, f32)`, `LineTo(f32, f32)`, `QuadTo(f32, f32, f32, f32)`, `CubicTo(f32, f32, f32, f32, f32, f32)`, `Close`
   - `Brush`: `Solid(Rgba)`, `LinearGradient { start: Point, end: Point, stops: Vec<(f32, Rgba)> }`, `RadialGradient { center: Point, radius: f32, stops: Vec<(f32, Rgba)> }`
   - `StrokeStyle`: `width: f32`, `round_cap: bool`, `round_join: bool`
   - `TextAlign` (`Left`, `Center`, `Right`), `TextVAlign` (`Top`, `Center`, `Bottom`), `FontWeight` (`Normal`, `Medium`, `SemiBold`, `Bold`), `TextStyle { family: Option<String>, size: f32, weight: FontWeight, italic: bool, ellipsis: bool, align: TextAlign, valign: TextVAlign, wrap: bool }`
   - `ImageId(u64)` and `ImageData { width: u32, height: u32, rgba: Vec<u8> }`
   - Extend `Renderer2D`:
     - `begin_frame(&mut self, width: u32, height: u32, scale: f32)`
     - `clear(&mut self, color: Rgba)`
     - `fill_rect(&mut self, rect: Rect, brush: &Brush)`
     - `stroke_rect(&mut self, rect: Rect, stroke: StrokeStyle, brush: &Brush)`
     - `fill_rounded_rect(&mut self, rect: Rect, radius: f32, brush: &Brush)`
     - `stroke_rounded_rect(&mut self, rect: Rect, radius: f32, stroke: StrokeStyle, brush: &Brush)`
     - `fill_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, brush: &Brush)`
     - `stroke_ellipse(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, stroke: StrokeStyle, brush: &Brush)`
     - `draw_line(&mut self, a: Point, b: Point, stroke: StrokeStyle, brush: &Brush)`
     - `fill_path(&mut self, path: &[PathCmd], brush: &Brush)`
     - `stroke_path(&mut self, path: &[PathCmd], stroke: StrokeStyle, brush: &Brush)`
     - `upload_image(&mut self, id: ImageId, data: &ImageData)` / `evict_image(&mut self, id: ImageId)`
     - `draw_image(&mut self, id: ImageId, dst: Rect, corner_radius: f32, opacity: f32)`
     - `push_clip_rect(&mut self, rect: Rect)`, `pop_clip_rect(&mut self)`
     - `push_clip_path(&mut self, path: &[PathCmd])`, `pop_clip_path(&mut self)`
     - `push_opacity(&mut self, alpha: f32)`, `pop_opacity(&mut self)`
     - `set_transform(&mut self, matrix: [f32; 6])`, `reset_transform(&mut self)`
     - `measure_text(&mut self, text: &str, style: &TextStyle, max_width: f32) -> Size`
     - `draw_text(&mut self, text: &str, style: &TextStyle, rect: Rect, color: Rgba)`
     - `end_frame(&mut self)`
   (Keep `NotchShape::to_path_cmds()` helper in `venu-core/src/notch/geom.rs` if useful!)
2. Copy `venu-src/PlusJakartaSans.ttf` and `venu-src/NotoSansDevanagari.ttf` into `crates/venu-platform-linux/assets/fonts/` and embed them via `include_bytes!`.
3. Implement `LinuxRenderer` in `crates/venu-platform-linux/src/renderer.rs` using `tiny-skia` + `cosmic-text` (+ `image` for PNG export in tests):
   - Maintain a `tiny_skia::Pixmap` framebuffer (`ARGB8888` / premultiplied RGBA; provide a helper `pixels_argb8888(&self) -> Vec<u8>` or `pixmap()` for Wayland `wl_shm` and `save_png(path)` for golden tests).
   - Implement clip stack (`Mask` for `push_clip_rect` and `push_clip_path`), opacity stack (layer pixmap or alpha modulation), affine transforms, linear & radial gradients, anti-aliased paths, rounded-corner image drawing, and crisp `cosmic-text` glyph rasterization with ellipsis truncation when `style.ellipsis` is true.
4. Wire `LinuxRenderer` into `LinuxPlatform` in `crates/venu-platform-linux/src/lib.rs`.
5. Write comprehensive unit + visual smoke tests in `crates/venu-platform-linux/tests/renderer_smoke.rs`:
   - Render a test notch silhouette (using `venu_core::notch::geom::NotchShape`), rounded rects, linear gradient border stroke, clipped text with ellipsis, and an uploaded test image; assert non-blank pixels, expected center/corner pixel colors, and save a PNG to `docs/port/spikes/phase2-renderer-smoke.png`.
6. Verify:
   - `cargo test --workspace` passes (all `venu-core` + `venu-platform-linux` tests).
   - `RUSTFLAGS="-D warnings" cargo check --workspace` passes with 0 warnings.
   - Write a short summary in `docs/port/phase2a-report.md`.
