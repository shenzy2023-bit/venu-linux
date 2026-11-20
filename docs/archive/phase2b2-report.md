# Phase 2b-2 Report — Complete `paint_panels.rs` & Golden Render Suite

## Summary

Completed the platform-independent port of `paint_panels.rs` in `crates/venu-core/src/notch/paint_panels.rs` over `Renderer2D`, and added the 7-case golden render integration test suite in `crates/venu-platform-linux/tests/golden_renders.rs` driving `Painter::paint` + `LinuxRenderer`.

## Ported Panel Implementations (`crates/venu-core/src/notch/paint_panels.rs`)

- **`paint_feedback`**: Hover highlight on `state.hot_shown` and press accent wash + expanding ripple clipped to the target's rounded rectangle via `rounded_rect_path` + `Renderer2D::push_clip_path` / `pop_clip_path`.
- **`paint_menu`**: Floating glass context menu card with 4-plate soft shadow, 1px hairline border, sliding hover/press highlight (with danger-red tinting on destructive items), `MenuRow::Separator`, `MenuRow::Item` (icon glyph, ellipsis-aware label, `menu_switch` toggle), and `MenuRow::Pair` (split two-button row with outward arrows).
- **`paint_now_playing`**: Empty-session placeholder wave and message; stacked (tall) and side-by-side layouts; accent halo behind album art; aspect-aware cover-fit `fill_media_art` or animated wave fallback; title/artist/album text; `paint_timeline` with `Geist Mono` elapsed/duration timestamps, progress track, accent fill, and thumb dot; and `paint_media_controls` transport buttons.
- **`paint_shelf`**: Empty state with pin glyph and guidance text; `PINNED` and `NEWEST IN <FOLDER>` section headings with `+N MORE IN SETTINGS` overflow badge; tile cards with uploaded RGBA8 icon bitmaps (`IconCache::get_or_upload`) or clean vector folder/file glyph fallback when no icon bitmap is uploaded, plus centred file labels and missing-file dimming.
- **`paint_clipboard`**: Disabled-state prompt, item count header, `CLEAR` action label, empty-state hint, and two-column history rows with monospace index badges and single-line text previews.
- **Visibility adjustments in `crates/venu-core/src/notch/paint.rs`**: Exposed `CachedArt`, `Painter::media_art`, and `rounded_rect_path` as `pub(super)` for `paint_panels.rs`.

## Golden Render Suite (`crates/venu-platform-linux/tests/golden_renders.rs`)

Generated and verified 7 golden PNG renders in `docs/port/spikes/golden/`:

| Test | Output PNG | Dimensions | Verified |
| :--- | :--- | :--- | :--- |
| `golden_compact_clock` | `golden_compact_clock.png` | `460x90` | Non-empty PNG, opaque center, transparent outside |
| `golden_split_pill` | `golden_split_pill.png` | `640x96` | Non-empty PNG, opaque center, transparent outside |
| `golden_media_expanded` | `golden_media_expanded.png` | `640x300` | Non-empty PNG, opaque center, transparent outside |
| `golden_toggles_expanded` | `golden_toggles_expanded.png` | `640x300` | Non-empty PNG, opaque center, transparent outside |
| `golden_notifications_expanded` | `golden_notifications_expanded.png` | `640x300` | Non-empty PNG, opaque center, transparent outside |
| `golden_border_rainbow` | `golden_border_rainbow.png` | `460x96` | Non-empty PNG, opaque center, transparent outside |
| `golden_context_menu` | `golden_context_menu.png` | `520x320` | Non-empty PNG, opaque center, transparent outside |

## Verification

- `cargo test --workspace --offline`: `100` passed in `venu_core`, `7` passed in `golden_renders`, `6` passed in `renderer_smoke` (`0` failed, `0` ignored).
- `RUSTFLAGS="-D warnings" cargo check --workspace --offline`: exited `0` with `0` warnings across all workspace crates.
