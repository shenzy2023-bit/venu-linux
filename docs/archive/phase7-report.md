# Phase 7 Report: Idle Redraw Spin Fix, Audit Hardening & Linux Packaging

## 1. Idle / Redraw Spin Fix (`crates/venu-platform-linux/src/window.rs`)

### Root Cause
In `LinuxAppLoop::poll_platform()`, `media_art` (`Option<(u64, ImageData)>`) was compared against `Some(self.media.art_generation())`:
```rust
if self.media_art.as_ref().map(|(g, _)| *g) != Some(art_gen) { ... }
```
When no media artwork was present (`artwork()` returning `None`), `self.media_art` remained `None`, so `None != Some(0)` evaluated to `true` on every loop iteration, requesting a redraw on every `wl_buffer.release` wakeup (~1244 FPS).

### Fix
- Added `media_art_gen: u64` to `LinuxAppLoop` and compared `art_gen != self.media_art_gen` so `artwork()` is only fetched and a redraw requested when the generation counter actually changes.
- Added an explicit `if self.frame_pending { self.needs_redraw = true; return; }` guard at the top of `LinuxAppLoop::draw` so `frame_pending` strictly gates rendering until `CompositorHandler::frame` resets `self.frame_pending = false`.

### Benchmark (`./target/release/venu --smoke-secs 10`)
- **Before fix (3s smoke):** `frames=3733 elapsed=3.00s avg_fps=1244.1`
- **After fix (10s smoke):**
  - `frames=2 elapsed=10.03s avg_fps=0.2`
  - Wall time: `10.51s`, CPU time (`utime + stime` from `/proc/<pid>/stat`): `0.060s`
  - Resting CPU%: **`0.571%`** (< 1% target)
  - Max RSS (`VmRSS` from `/proc/<pid>/status`): **`65824 KiB` (`64.28 MiB`)**

## 2. Codex Audit Items Closed
- `crates/venu-platform-linux/src/webhook.rs`: verified `push_event` enforces `MAX_EVENT_QUEUE = 128` by draining oldest events before pushing.
- `crates/venu-platform-linux/src/tray.rs`: bounded the tray action channel with `mpsc::sync_channel(MAX_TRAY_ACTIONS)` (`MAX_TRAY_ACTIONS = 64`), switched `VenuTray::send` to `try_send`, and bounded `VecDeque` in `poll_events` to `MAX_TRAY_ACTIONS`.
- `crates/venu-platform-linux/src/window.rs`: updated `open_settings` to cleanly reap/kill an errored `settings_child` and implemented `Drop for LinuxAppLoop` to terminate and `wait()` on any running `settings_child` on shutdown.

## 3. Linux Packaging & Documentation
- Created `packaging/linux/venu.desktop`
- Created `packaging/linux/venu.service`
- Created `packaging/linux/install.sh` and `packaging/linux/uninstall.sh` (`chmod +x`)
- Created `packaging/linux/venu.spec` and added `[package.metadata.generate-rpm]` to `crates/venu/Cargo.toml`
- Created initial Linux documentation (merged into root `README.md`) with Fedora 44 KDE Plasma 6 build, install, hook usage, Wayland differences, and MIT attribution to Nakul Srivastava (`imnakul/venu---Dynamic-Notch-for-Windows`)
- Updated `docs/port/parity-ledger.md` (`PKG-01` marked `Verified`, totals updated to 40/51 Verified, 0 Pending)

## 4. Verification Outputs
- `RUSTFLAGS="-D warnings" cargo test --workspace --offline`: **151 passed, 0 failed, 0 warnings** (`venu_core`: 102, `venu_platform_linux`: 36, `golden_renders`: 7, `renderer_smoke`: 6)
- `RUSTFLAGS="-D warnings" cargo build --release --offline -p venu`: **exit 0, 0 warnings**
- `HOME=/tmp/venu-install-test ./packaging/linux/install.sh --dry-run` & `install.sh` & `uninstall.sh`: installed all user-space artifacts cleanly and removed all installed files cleanly.
