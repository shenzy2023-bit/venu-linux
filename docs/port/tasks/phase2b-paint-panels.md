# Task: Phase 2b-2 – Complete `paint_panels.rs` & Produce Golden Render Suite

Working directory: `/home/efe/project/deneme`
Reference source:
- `/home/efe/project/deneme/venu-src/src/notch/paint_panels.rs` (1,130 lines)
- `/home/efe/project/deneme/crates/venu-core/src/notch/paint_panels.rs` (Phase 2b-1 partial stub)
- `/home/efe/project/deneme/crates/venu-core/src/notch/paint.rs`
- `/home/efe/project/deneme/crates/venu-platform-linux/src/renderer.rs`

## Environment rules
- Always use `--offline` for `cargo` commands.
- Keep all coordinates, radii, spacings, colors, icons, and text styles faithful to `venu-src/src/notch/paint_panels.rs`.

## Steps
1. Port all remaining methods in `venu-src/src/notch/paint_panels.rs` into `crates/venu-core/src/notch/paint_panels.rs`:
   - `paint_menu`: full context menu card, rows, icons, separators, hover/selection highlight, checkmarks, sub-menu chevrons.
   - `paint_now_playing`: full album art rounded thumbnail, track title, artist, source app, seek bar timeline, elapsed/duration timestamps, play/pause/prev/next controls.
   - `paint_shelf`: pinned & recent folder grid tiles, file/folder icons, labels, overflow badge, empty state.
   - `paint_clipboard`: two-column history list, index badges, text preview, empty state.
   - `paint_feedback`: target-clipped hover highlight and press ripple.
   - Icon handling: instead of Win32 HICON/WIC decoding, accept `ImageData` or fallback clean vector glyphs when no icon bitmap is uploaded.
2. Add a golden-render integration test in `crates/venu-platform-linux/tests/golden_renders.rs` that instantiates `Painter` + `LinuxRenderer`, drives `Painter::draw` with realistic fixture `PaintInputs`, and saves PNGs into `docs/port/spikes/golden/`:
   - `golden_compact_clock.png` (resting pill with Clock)
   - `golden_split_pill.png` (split pill: Clock + Media + Stats)
   - `golden_media_expanded.png` (expanded Media with synthetic album art, progress bar, controls)
   - `golden_toggles_expanded.png` (Quick Toggles slide)
   - `golden_notifications_expanded.png` (Notification center with unread items)
   - `golden_border_rainbow.png` (Rainbow border effect on resting pill)
   - `golden_context_menu.png` (Right-click glass menu open)
   Assert in each test that the rendered PNG is non-empty, has the expected dimensions, and contains non-transparent notch pixels in the center and transparent pixels outside the silhouette.
3. Verify:
   - `cargo test --workspace --offline` passes with 0 failures.
   - `RUSTFLAGS="-D warnings" cargo check --workspace --offline` passes with 0 warnings.
   - Write `docs/port/phase2b2-report.md` summarizing the ported panels and golden render verification.
