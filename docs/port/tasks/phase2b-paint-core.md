# Task: Phase 2b-1 – Port `paint.rs` into `venu-core/src/notch/paint.rs` via `Renderer2D`

Working directory: `/home/efe/project/deneme`
Reference source:
- `/home/efe/project/deneme/venu-src/src/notch/paint.rs` (4,667 lines)
- `/home/efe/project/deneme/venu-src/src/notch/paint_panels.rs` (for signatures called by `paint.rs`)
- `/home/efe/project/deneme/crates/venu-core/src/platform.rs` (`Renderer2D`, `PathCmd`, `Brush`, `StrokeStyle`, `TextStyle`, `ImageId`, `ImageData`)
- `/home/efe/project/deneme/crates/venu-core/src/notch/mod.rs`

## Environment rules
- Always use `--offline` for `cargo` commands (no network in worker sandbox).
- Do NOT drop any slide, border effect, split pill, satellite pod, animation, color token, or geometry math from `venu-src/src/notch/paint.rs`. Keep all coordinates, sizes, colors, and timings identical.

## Steps
1. Read `venu-src/src/notch/paint.rs` carefully and port `Scene`, `SegmentDraw`, `PodDraw`, `Painter`, `IconCache`, `Clock`, and all painting methods into `crates/venu-core/src/notch/paint.rs` using `&mut dyn Renderer2D` (or generic `R: Renderer2D`) instead of `ID2D1DCRenderTarget` / `IDWriteFactory`.
   - Note on images (`CachedImage` / `CachedArt`): `Painter` can accept raw `ImageData` (RGBA bytes) and upload via `renderer.upload_image(id, &data)` / `renderer.evict_image(id)` instead of decoding via WIC! (Actual PNG/JPEG decoding from bytes or file path can be passed in as `ImageData` or decoded if `image` crate is in `venu-core` — check `venu-core/Cargo.toml`; `image` is already cached in `~/.cargo` if needed, or keep `ImageData` in `Scene`.)
   - Note on `paint_panels.rs` methods called from `paint.rs` (like `draw_toggles`, `draw_shelf`, `draw_clipboard`, `draw_calendar`, `draw_menu`, etc.): create a clean `crates/venu-core/src/notch/paint_panels.rs` with stub or ported signatures if needed so `paint.rs` compiles cleanly, and Phase 2b-2 will complete `paint_panels.rs` in full.
2. Expose `pub mod paint;` and `pub mod paint_panels;` in `crates/venu-core/src/notch/mod.rs`.
3. Verify:
   - `cargo test -p venu-core --offline` passes (all 96+ tests).
   - `RUSTFLAGS="-D warnings" cargo check --workspace --offline` passes with 0 errors and 0 warnings.
4. Write a concise progress note to `docs/port/phase2b1-report.md` noting which slides/effects are complete in `paint.rs` and which `paint_panels.rs` methods remain for Phase 2b-2.
