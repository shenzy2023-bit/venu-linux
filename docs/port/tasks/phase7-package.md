# Task: Phase 7 – Fix 1056 FPS Idle/Redraw Spin, Close Remaining Codex Findings & Add Linux Packaging

Working directory: `/home/efe/project/deneme`

## Environment rules
- Always use `--offline` for `cargo` commands.
- Keep `RUSTFLAGS="-D warnings"` clean (0 warnings).
- No `sudo` (user-space install scripts targeting `~/.local` and `~/.config/systemd/user/`).

## Steps
1. **Fix unthrottled 1056 FPS redraw spin in `crates/venu-platform-linux/src/window.rs`:**
   - Ensure `frame_pending: bool` strictly gates rendering: when a frame is submitted with `wl_surface.frame()`, set `frame_pending = true` and do NOT draw again until `CompositorHandler::frame` resets `frame_pending = false`.
   - When resting static (no active spring, no border effect, no marquee, no media wave, no menu animation, no caret blink), do NOT call `request_frame` or force redraws on every loop tick — only redraw when actual state/text/minute/stats changed!
   - Re-verify with `./target/release/venu --smoke-secs 10` measuring `/proc/<pid>/stat` CPU% and `avg_fps`: resting CPU must drop from ~77% down to **< 1%**, and `frames` over 10s when idle must be low (not 10,000!).
2. **Close remaining Codex audit items:**
   - `crates/venu-platform-linux/src/webhook.rs`: enforce `MAX_EVENT_QUEUE` when pushing into the event queue (drop oldest or reject if full).
   - `crates/venu-platform-linux/src/tray.rs`: bound the tray action channel (`mpsc::sync_channel(64)`) and `VecDeque` (`MAX_TRAY_ACTIONS = 64`).
   - `crates/venu-platform-linux/src/window.rs`: reap/terminate `settings_child` cleanly on shutdown or before spawning a replacement (`try_wait` / `kill` + `wait`).
3. **Linux Packaging & Installers (`packaging/linux/`):**
   - `packaging/linux/venu.desktop` (Desktop entry with `Exec=venu`, `Icon=venu`, `Categories=Utility;`)
   - `packaging/linux/venu.service` (systemd `--user` unit: `After=graphical-session.target`, `PartOf=graphical-session.target`, `ExecStart=%h/.local/bin/venu`, `Restart=on-failure`)
   - `packaging/linux/install.sh` & `uninstall.sh` (`chmod +x`): installs `./target/release/venu` to `~/.local/bin/venu`, icon (`venu-src/assets/icon.png`) to `~/.local/share/icons/hicolor/256x256/apps/venu.png`, `.desktop` to `~/.local/share/applications/venu.desktop`, hook scripts (`scripts/notch-hooks/*.sh`) to `~/.local/share/venu/hooks/`, and `venu.service` to `~/.config/systemd/user/venu.service` (optionally enabling with `systemctl --user`). Note: do NOT run `install.sh` globally or leave a daemon running after tests; you may test `install.sh --dry-run` or against a temp `HOME`!
   - `packaging/linux/venu.spec` (RPM spec file for Fedora 44) and `[package.metadata.generate-rpm]` in `crates/venu/Cargo.toml` if helpful.
   - `README-LINUX.md`: clear Fedora KDE Plasma 6 build, install, hook usage, and known Wayland differences, preserving MIT license attribution to Nakul (`imnakul/venu---Dynamic-Notch-for-Windows`).
4. **Update `docs/port/parity-ledger.md`:**
   - Mark the packaging item (`PACK-01` or equivalent) as `Verified` with the exact created files and test evidence.
5. **Final Verification:**
   - `RUSTFLAGS="-D warnings" cargo test --workspace --offline` (all pass, 0 warnings)
   - `RUSTFLAGS="-D warnings" cargo build --release --offline -p venu` (0 warnings)
   - `./target/release/venu --smoke-secs 10` with CPU% & RSS measurement recorded in `docs/port/phase7-report.md`.
   - Test `packaging/linux/install.sh` into a temporary `HOME=/tmp/venu-install-test` directory and verify `uninstall.sh` removes all installed files cleanly.
