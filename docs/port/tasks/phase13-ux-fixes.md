# Phase 13 Task: Fix Clipped Notch Surface, Keyboard Edit Lock & Slide Navigation

## Goal
Fix the 3 live UX bugs observed in KDE Plasma 6 Wayland testing:
1. Clipped left/right sides of expanded notch (`SURFACE_W = 680` < default `expanded_width = 760` + flare/pods).
2. Stuck in `"Set what you are working on|"` text-edit mode (`OnDemand` keyboard interactivity does not grant focus on the click that enabled it, so Enter/Esc/typing never arrive).
3. Inability to navigate between slides via bottom dots, mouse wheel (`value120` / `scroll_pages`), or Left/Right arrow keys.

## References to Read First
- `crates/venu-platform-linux/src/window.rs` (`SURFACE_W`, `sync_keyboard_interactivity`, `targets`, `handle_left_click`, `KeyboardHandler`, `PointerHandler::Axis`)
- `crates/venu-core/src/notch/paint.rs` (find where the bottom pagination dots are drawn so hitboxes match exact coordinates)
- `crates/venu-core/src/notch/layout.rs` (`Hit` enum)
- `crates/venu-core/src/notch/state.rs` (`step_slide`, `begin_edit`, `cancel_edit`, `commit_edit`, `active`, `face_override`)

## Requirements

1. **Dynamic / Sufficient Layer-Shell Surface Size (`crates/venu-platform-linux/src/window.rs`):**
   - Replace the hardcoded `SURFACE_W = 680` with a dynamic calculation based on `cfg` (covering `expanded_width` / slide max width + `2 * flare` + `2 * max_pod_width` + horizontal offset margin, minimum `1080` px, clamped to active output width if known).
   - Resize `layer.set_size(...)` when config changes require a larger surface, and size `SlotPool` appropriately.
   - Add a unit test verifying `compute_surface_size(&AppConfig::default(), Some(1920))` is strictly wider than `expanded_width` + flare + pods so no clipping occurs.

2. **Keyboard Interactivity & Edit Mode Escape (`crates/venu-platform-linux/src/window.rs`):**
   - Update `sync_keyboard_interactivity()`:
     - `KeyboardInteractivity::Exclusive` while `self.state.editing || self.menu.is_some()` so Wayland compositors (KWin) immediately route `Return`, `Escape`, `BackSpace`, and `utf8` typing right after clicking `"Set what you are working on"` or `"Add to the list"`.
     - `KeyboardInteractivity::OnDemand` while `self.state.is_open()` (and not editing/menu) so `Escape` and `Left`/`Right` arrows work on the open notch.
     - `KeyboardInteractivity::None` when closed and idle.
     - Commit the surface when interactivity changes if a draw isn't already imminent.
   - In `handle_left_click`: if `self.state.editing` and the user clicks outside `Hit::Focus` / `Hit::StatusAdd` / `Hit::StatusPlus` (or clicks a slide dot), call `self.state.cancel_edit()` so the user can never get trapped in edit mode.

3. **Slide Navigation (Dots, Scroll Wheel, Arrow Keys):**
   - **`crates/venu-core/src/notch/layout.rs`:** Add `Hit::SlideDot(usize)` and a helper `slide_dot_rects(shape: NotchShape, count: usize) -> Vec<Rect>` matching the exact dot positions drawn in `paint.rs` (with generous clickable padding around each dot). Add a unit test verifying hit rect count and non-overlapping spacing.
   - **`crates/venu-platform-linux/src/window.rs`:**
     - In `targets()`: when `self.state.is_open()` and `slides.len() > 1`, emit `Target::rect(Hit::SlideDot(i), r, 6.0)` for each dot.
     - In `handle_left_click`: handle `Hit::SlideDot(idx)` by cancelling any active edit and jumping to slide `idx` (using `self.state.step_slide(idx as i32 - self.state.active as i32, &self.cfg)` or equivalent).
     - In `PointerHandler::pointer_frame` (`Axis`):
       - Check `self.cfg.notch.scroll_pages().applies(self.state.is_open())` (matching Windows `window.rs`).
       - Support `vertical.discrete`, `vertical.value120` (step when accumulated `>= 120` or `<= -120`), `horizontal.discrete`, `horizontal.value120`, and `absolute` fallback!
       - When `!self.state.is_open()`, set `self.state.face_override = true;` so scrolling the closed pill sticks on the chosen slide.
     - In `KeyboardHandler::press_key`: when `!self.state.editing && self.menu.is_none() && self.state.is_open()`, handle `Keysym::Left` (`step_slide(-1)`) and `Keysym::Right` (`step_slide(1)`).

4. **Verification (`--offline` for cargo):**
   - Run `RUSTFLAGS="-D warnings" cargo test --workspace --offline`.
   - Run `RUSTFLAGS="-D warnings" cargo build --release --offline -p venu`.
   - Run `./target/release/venu --smoke-secs 4` and verify exit 0 and `avg_fps < 1.0`.
   - Write `docs/port/phase13-report.md` with exact observed outputs.
