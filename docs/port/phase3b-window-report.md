# Phase 3b Report – Linux Layer-Shell Window, Input Loop & `venu` Binary Wiring

## Summary of Changes
1. **`crates/venu-platform-linux/Cargo.toml`**
   - Added `smithay-client-toolkit = "0.21.1"`, `wayland-client = "0.31.15"`, `wayland-protocols = { version = "0.32.13", features = ["client", "staging"] }`, and `zbus = "5.19.0"`.
2. **`crates/venu-platform-linux/src/renderer.rs`**
   - Added `LinuxRenderer::write_argb8888(&self, dst: &mut [u8])` for zero-allocation `ARGB8888` copy into Wayland `wl_shm` `SlotPool` buffers.
3. **`crates/venu-platform-linux/src/fullscreen.rs`**
   - Implemented `FullscreenMonitor`: a persistent background-thread KWin Scripting D-Bus monitor (`org.kde.kwin.Scripting` + `org.venu.FsProbe`) that updates an `Arc<AtomicBool>` without blocking the Wayland event loop and degrades gracefully to `false` on non-KWin compositors.
4. **`crates/venu-platform-linux/src/window.rs`**
   - Implemented `LinuxAppLoop` and `run(AppConfig, RunOptions)` with:
     - `zwlr_layer_shell_v1` `Layer::Overlay`, `Anchor::TOP` (with `Anchor::LEFT`/`Anchor::RIGHT` per `NotchAlign`), `exclusive_zone(-1)`, and `WlOutput` selection by `--output` name or `cfg.notch.monitor_index`.
     - `ext_background_effect_v1` blur region computed from `shape_scanline_rects(&shape.inset(1.0))` (1px inset to mitigate the compositor halo), updated when the notch animates or resizes.
     - `wl_surface.set_input_region` updated from `NotchShape` + pods + open `MenuView` rect, or empty region when `click_through` or fullscreen suppression is active.
     - Pointer (`Enter`, `Leave`, `Motion`, `Press`, `Release`, `Axis` scroll) and Keyboard (`Escape`, `Up`/`Down`/`Return`, inline edit typing) forwarding into `NotchState` and `MenuView`, with `KeyboardInteractivity::OnDemand` while menu/editing is active.
     - On-demand `wl_surface.frame` pacing: requests frame callbacks only while springs, border effects, badges, menu, editing caret, or `Motion::Continuous` are active; rests completely idle otherwise.
     - Fullscreen suppression via `FullscreenMonitor`.
     - Added unit tests `scanline_rects_non_empty_and_inset_smaller` and `scanline_rects_empty_on_zero_shape`.
5. **`crates/venu-platform-linux/src/lib.rs`**
   - Exported `pub mod fullscreen;` and `pub mod window;` and updated `LinuxPlatform::name()` to `"linux-wayland"`.
6. **`crates/venu/src/main.rs`**
   - Wired Linux `main()` to load `AppConfig`, initialize `LinuxPlatform`, parse `--smoke-secs <N>` and `--output <NAME>`, and run `venu_platform_linux::window::run(...)`.

## Verification Results

### 1. `RUSTFLAGS="-D warnings" cargo check --workspace --offline`
- **Exit code:** `0`
- **Output:**
  ```
      Checking venu-platform-linux v0.6.1 (/home/efe/project/deneme/crates/venu-platform-linux)
      Checking venu v0.6.1 (/home/efe/project/deneme/crates/venu)
      Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.37s
  ```

### 2. `cargo test --workspace --offline`
- **Exit code:** `0`
- **Results:**
  - `venu_core` unit tests: `102 passed; 0 failed; 0 ignored`
  - `venu_platform_linux` unit tests: `2 passed; 0 failed; 0 ignored` (`scanline_rects_empty_on_zero_shape`, `scanline_rects_non_empty_and_inset_smaller`)
  - `venu_platform_linux` `golden_renders`: `7 passed; 0 failed; 0 ignored`
  - `venu_platform_linux` `renderer_smoke`: `6 passed; 0 failed; 0 ignored`
  - `venu` / `venu_platform_win` / doc-tests: `0 passed; 0 failed`

### 3. `cargo run -p venu --offline -- --smoke-secs 3` (active Wayland session)
- **Exit code:** `0`
- **Output:**
  ```
  venu 0.6.1 (platform: linux-wayland)
  venu exited cleanly: frames=1 elapsed=3.00s avg_fps=0.3
  ```
- Confirms Wayland connection, `Layer::Overlay` surface creation/configure, initial frame render, 0%-CPU idle frame pacing while static (1 frame over 3.00s), and clean exit via `wl_display.sync` timer wake.

## Unverified / Not Yet Tested Behavior
- Multi-monitor output selection with 2+ physical/virtual outputs (`--output` / `monitor_index > 0`).
- HiDPI fractional or integer scaling (`scale_factor > 1`).
- Live interactive pointer hover/click/scroll, right-click context menu navigation, and KWin fullscreen window suppression transitions under user input.
