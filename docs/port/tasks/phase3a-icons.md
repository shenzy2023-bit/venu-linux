# Task: Phase 3a – Fix Segoe PUA Icon Glyphs for Linux (`paint.rs` & `paint_panels.rs`)

Working directory: `/home/efe/project/deneme`
Problem observed in `docs/port/spikes/golden/golden_toggles_expanded.png` and `golden_context_menu.png`:
Windows Venu uses Segoe Fluent Icons / Segoe MDL2 Assets PUA codepoints (`\u{E...}` / `\u{F...}`), which do not exist in `PlusJakartaSans.ttf`. On Linux, `cosmic-text` falls back to random system fonts, producing distorted glyphs.

## Environment rules
- Always use `--offline` for `cargo` commands.
- Keep `venu-core` platform-independent.

## Steps
1. Search `crates/venu-core/src/notch/paint.rs` and `crates/venu-core/src/notch/paint_panels.rs` (and `menu.rs`, `toggles.rs`, `state.rs`) for all PUA icon strings / `SEGOE_ICONS` / `\u{E...}` / `\u{F...}` codepoints.
2. Add a clean vector icon helper module `crates/venu-core/src/notch/icons.rs` (exposed in `notch/mod.rs`) that draws crisp geometric vector icons via `&mut dyn Renderer2D` (`draw_line`, `stroke_rounded_rect`, `fill_ellipse`, `stroke_ellipse`, `fill_path`, `stroke_path`) matching each Venu icon's meaning:
   - Microphone (mic capsule + stand)
   - Speaker / Sound (speaker cone + waves)
   - Moon / Dark mode (crescent)
   - Sun / Light / Keep awake (coffee cup or sun/eye)
   - Settings (gear), Pin (pushpin), Click-through (cursor), Previous / Next (chevrons/arrows), Quit (power/close)
   - Notification bell, Clock, Calendar, Timer, Stats, Media, Shelf/Folder, Clipboard, AI/Sparkle, Checkmark, Trash/Clear.
3. Replace PUA `draw_text` icon calls in `paint.rs` and `paint_panels.rs` with `icons::draw_icon(r, codepoint_or_kind, rect, color)` (or intercept PUA codepoints cleanly so both `paint.rs` and `paint_panels.rs` render crisp vector icons at any DPI).
4. Re-run `cargo test --workspace --offline` to regenerate `docs/port/spikes/golden/*.png`.
5. Write a short summary in `docs/port/phase3a-icons-report.md` listing every mapped PUA codepoint.
