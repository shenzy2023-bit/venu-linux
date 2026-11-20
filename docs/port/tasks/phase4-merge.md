# Task: Phase 4 Merge – Wire All Linux Platform Modules into `LinuxPlatform` & `window.rs`

Working directory: `/home/efe/project/deneme`
Modules to wire (all created in `crates/venu-platform-linux/src/`):
- `media.rs`, `notifications.rs`, `power.rs`, `webhook.rs`, `audio.rs`, `stats.rs`, `toggles.rs`, `clipboard.rs`, `hotkeys.rs`
- Also check `venu-core/src/notch/shelf.rs` (`FolderWatcher` trait) and `venu-core/src/notch/paint.rs` (`PaintInputs`, `StatsView`, `ToggleStates`, `NotificationState`, etc.)

## Environment rules
- Always use `--offline` for `cargo` commands (`ureq`, `sysinfo`, `nvml-wrapper`, `arboard`, `notify`, `image` are all cached in `~/.cargo`).
- Keep `RUSTFLAGS="-D warnings"` clean (0 warnings).

## Steps
1. Update `crates/venu-platform-linux/Cargo.toml`:
   - Add `ureq = "2"`, `sysinfo = "0.33"`, `nvml-wrapper = "0.10"`, `arboard = "3"`, `notify = "7"`.
   - Enable `"jpeg"` and `"webp"` features on `image` alongside `"png"`.
2. Update `crates/venu-platform-linux/src/lib.rs`:
   - Declare `pub mod audio; pub mod clipboard; pub mod hotkeys; pub mod media; pub mod notifications; pub mod power; pub mod stats; pub mod toggles; pub mod webhook;` (keep `fullscreen`, `renderer`, `window`).
   - Wire `LinuxMediaProvider`, `LinuxNotificationProvider`, `LinuxAudioControl`, `LinuxPowerProvider`, `LinuxSystemStats`, `LinuxClipboard`, `LinuxGlobalHotkeys` into `LinuxPlatform` (replacing the remaining `Stub*` types for those traits).
3. Update `crates/venu-platform-linux/src/window.rs`:
   - Feed live `MediaSnapshot` + `artwork()` from `LinuxMediaProvider` into `NotchState` / `PaintInputs`, and dispatch media control clicks (`PlayPause`, `Next`, `Previous`) back to `LinuxMediaProvider`.
   - Poll `LinuxNotificationProvider::drain_captured()` and `WebhookServer::drain_events()` (spawned on the configured webhook port) into `NotchState` / notification center / AI usage & agent pods.
   - Poll `LinuxPowerProvider`, `LinuxSystemStats`, `LinuxAudioControl`, `LinuxToggles` (mic mute, sound mute, dark mode, keep awake), `LinuxClipboard`, and `LinuxGlobalHotkeys` into `PaintInputs` and handle toggle/shelf/clipboard clicks!
   - Implement a simple `LinuxFolderWatcher` (using `notify` or periodic `std::fs` check) for `shelf::FolderWatcher` if `NotchState` uses it.
4. Verify:
   - `cargo test --workspace --offline` passes (all `venu-core` + `venu-platform-linux` unit, renderer, and golden tests!).
   - `RUSTFLAGS="-D warnings" cargo check --workspace --offline` passes with 0 errors and 0 warnings.
   - Run `cargo run -p venu --offline -- --smoke-secs 3` and confirm clean live startup and exit `0`.
5. Write `docs/port/phase4-merge-report.md` summarizing wired traits, test counts, and any remaining items for Phase 5 (Settings `egui`, `ksni` tray, `rfd` dialogs, autostart, wallpaper colors).
