# Task: Phase 3b – Linux Layer-Shell Window, Input Loop & `venu` Binary Wiring

Working directory: `/home/efe/project/deneme`
Reference code:
- `/home/efe/project/deneme/spikes/layer-notch/src/` (working SCTK 0.21 + `ext_background_effect_v1` + `outputs.rs` + `fullscreen.rs`)
- `/home/efe/project/deneme/venu-src/src/notch/window.rs` & `venu-src/src/main.rs` (for state machine driving, hover/click/Esc/scroll/menu interaction)
- `/home/efe/project/deneme/crates/venu-core/src/notch/state.rs` & `paint.rs` & `geom.rs`
- `/home/efe/project/deneme/crates/venu-platform-linux/src/renderer.rs`

## Environment rules
- Always use `--offline` for `cargo` commands (`smithay-client-toolkit 0.21`, `wayland-client 0.31`, `wayland-protocols 0.32`, `zbus 5.19` are already cached in `~/.cargo`).
- Do NOT edit `crates/venu-core/src/notch/paint.rs` or `paint_panels.rs` (another worker is updating icons there); only edit `crates/venu-platform-linux/` and `crates/venu/`.

## Steps
1. Update `crates/venu-platform-linux/Cargo.toml` to add `smithay-client-toolkit = "0.21.1"`, `wayland-client = "0.31.15"`, `wayland-protocols = { version = "0.32.13", features = ["client", "staging"] }`, `zbus = "5.19.0"`.
2. Implement `crates/venu-platform-linux/src/window.rs` (`LinuxWindow` / `LinuxAppLoop`):
   - `Layer::Overlay`, `Anchor::TOP` (or `Anchor::BOTTOM` per `AppConfig`), `exclusive_zone(-1)`, `WlOutput` selection by monitor name from `OutputState`.
   - `ext_background_effect_v1` blur region computed from `NotchShape` scanline rects **inset by 1px** (mitigates the 1px halo observed in Spike 2), updated whenever the notch animates or resizes.
   - `wl_surface.set_input_region` updated from `NotchShape` (plus open context menu rect when menu is open), or empty region when click-through mode is active.
   - Pointer events (`Enter`, `Leave`, `Motion`, `Press`, `Release`, `Axis` scroll) and Keyboard events (`Escape`, `Up`/`Down`/`Enter` for menu) forwarded into `venu-core`'s `NotchState` / `State` machine.
   - Frame pacing: request `wl_surface.frame` ONLY while `state.animating()` / active border effect / marquee / wave is running; go completely idle (0% CPU) when resting static!
   - Fullscreen suppression: persistent KWin Scripting D-Bus monitor (or throttled check) so the notch hides/suppresses over fullscreen windows.
3. Wire `crates/venu/src/main.rs`:
   - On Linux (`#[cfg(target_os = "linux")]`), load `AppConfig`, initialize `LinuxPlatform` + `Painter`, and run the live Wayland event loop!
   - Support `--smoke-secs <N>` CLI flag for automated headless/live verification runs that exit cleanly after N seconds with frame/FPS stats.
4. Verify:
   - `cargo test --workspace --offline` passes.
   - `RUSTFLAGS="-D warnings" cargo check --workspace --offline` passes with 0 warnings.
   - Run `cargo run -p venu --offline -- --smoke-secs 3` under the active Wayland session and verify it opens cleanly, renders frames, and exits 0. (Do NOT save full-screen user screenshots; if taking a screenshot, use `backdrop` and crop.)
5. Write `docs/port/phase3b-window-report.md` with exact build/run outputs and any unverified behavior (like 2+ monitors or HiDPI).
