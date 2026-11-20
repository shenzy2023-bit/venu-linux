# Phase 13 Report: Clipped Notch Surface, Keyboard Edit Lock & Slide Navigation Fixes

## Summary of Changes

1. **Dynamic Layer-Shell Surface Sizing (`crates/venu-platform-linux/src/window.rs`):**
   - Replaced hardcoded `SURFACE_W = 680` with `MIN_SURFACE_W = 1080` and `compute_surface_size(&AppConfig, Option<u32>) -> (u32, u32)`.
   - `compute_surface_size` accounts for the widest expanded/collapsed slide width (`expanded_width` and per-slide overrides), `2 * shoulder` flares, `2 * max_pod_reach`, `max_split_extra`, horizontal `offset_x` margin, and clamps to the active Wayland output width when known.
   - Initialized `SlotPool` and `layer.set_size(...)` using `compute_surface_size`, updated `configure` fallback dimensions, and resized `layer.set_size(...)` + `layer.commit()` on config reload when dimensions change.
   - Added unit test `window::tests::surface_size_covers_expanded_panel_flare_and_pods`.

2. **Keyboard Interactivity & Edit Mode Escape (`crates/venu-platform-linux/src/window.rs`):**
   - Updated `sync_keyboard_interactivity()` to request `KeyboardInteractivity::Exclusive` while `self.state.editing || self.menu.is_some()`, `KeyboardInteractivity::OnDemand` while `self.state.is_open()`, and `KeyboardInteractivity::None` when closed and idle, committing the layer surface immediately if a draw is not already pending.
   - Updated `handle_left_click()` to call `self.state.cancel_edit()` when clicking outside `Hit::Focus`, `Hit::StatusAdd`, and `Hit::StatusPlus` (including empty space or slide dots).

3. **Slide Navigation (`crates/venu-core/src/notch/layout.rs`, `crates/venu-platform-linux/src/window.rs`, `crates/venu-platform-win/src/notch/window.rs`):**
   - Added `Hit::SlideDot(usize)` and `slide_dot_rects(shape: NotchShape, count: usize) -> Vec<Rect>` matching `paint_pagination` coordinates (`gap = 12.0`, `y = shape.bottom - 16.0`) with non-overlapping `11x16` hitboxes.
   - Added unit test `notch::layout::tests::slide_dot_rects_count_and_non_overlapping`.
   - Emitted `Target::rect(Hit::SlideDot(i), r, 6.0)` in `targets()` when open with `slides.len() > 1`, and handled `Hit::SlideDot(idx)` in `handle_left_click()`.
   - Updated `PointerHandler::pointer_frame` (`Axis`) to check `self.cfg.notch.scroll_pages().applies(self.state.is_open())`, handle `discrete`, `value120` (accumulating to `±120`), and `absolute` fallback, and set `self.state.face_override = true` when scrolling the closed pill.
   - Added `Keysym::Left` and `Keysym::Right` slide stepping in `KeyboardHandler::press_key` when open and not editing or in a menu.

## Exact Verification Outputs

### Workspace Tests
Command: `RUSTFLAGS="-D warnings" cargo test --workspace --offline`
Exit code: `0`

```text
     Running unittests src/main.rs (target/debug/deps/venu-1d421d44a8e1ac65)
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running tests/startup_smoke.rs (target/debug/deps/startup_smoke-fc548bf2d5e771cb)
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running unittests src/lib.rs (target/debug/deps/venu_core-34f20e12cdf2653c)
test result: ok. 111 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
     Running unittests src/lib.rs (target/debug/deps/venu_platform_linux-166748305027a96c)
test result: ok. 49 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.59s
     Running tests/golden_renders.rs (target/debug/deps/golden_renders-745258a22e77a586)
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.27s
     Running tests/renderer_smoke.rs (target/debug/deps/renderer_smoke-b0ff159e80965021)
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.12s
     Running unittests src/lib.rs (target/debug/deps/venu_platform_win-95a8c2c350324569)
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

### Release Build
Command: `RUSTFLAGS="-D warnings" cargo build --release --offline -p venu`
Exit code: `0`

```text
   Compiling venu-core v0.6.1 (/home/efe/project/deneme/crates/venu-core)
   Compiling venu-platform-linux v0.6.1 (/home/efe/project/deneme/crates/venu-platform-linux)
   Compiling venu v0.6.1 (/home/efe/project/deneme/crates/venu)
    Finished `release` profile [optimized] target(s) in 15.68s
```

### 4-Second Smoke Test
Command: `./target/release/venu --smoke-secs 4`
Exit code: `0`

```text
venu 0.6.1 (platform: linux-wayland)
[venu-webhook] failed to start server: Address already in use (os error 98)
[venu-hotkeys] global shortcuts require an interactive portal session or KDE Custom Shortcuts (`venu --toggle` / `venu --click-through` in System Settings)
venu exited cleanly: frames=3 elapsed=4.05s avg_fps=0.7
```
