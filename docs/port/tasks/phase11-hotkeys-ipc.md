# Phase 11 Task: Single-Instance Control IPC, CLI Actions & Global Hotkey Path (P11 / G4 & SYS-03)

## Goal
Implement a clean Unix-socket Single-Instance & Control IPC (`$XDG_RUNTIME_DIR/venu-control.sock`, fallback `/tmp/venu-control-<uid>.sock`) so CLI commands (`--toggle`, `--click-through`, `--settings`) and secondary `venu` launches signal the running overlay instance, add KDE-friendly `.desktop` Actions, and improve `hotkeys.rs` diagnostics/behavior on KDE Plasma 6.8.2.

## Requirements

1. **Single-Instance & Control IPC (`crates/venu-platform-linux/src/ipc.rs`, exported from `lib.rs`):**
   - Commands supported over `$XDG_RUNTIME_DIR/venu-control.sock` (`0o600` permissions, bounded read, short timeout):
     - `toggle` (toggle notch expanded/collapsed)
     - `click-through` (toggle click-through mode)
     - `settings` (open/focus settings window)
     - `ping` (returns `ok\n` for health/single-instance check)
   - `ControlServer::bind()`: binds the Unix socket (if an active instance responds to `ping`, return `AlreadyRunning` instead of clobbering!). Stale socket files (connection refused) are safely unlinked and rebound.
   - `send_control_command(cmd: &str) -> Result<bool, String>`: connects and sends command, returns `Ok(true)` if an active instance received it, `Ok(false)` if no instance is running.
   - Unit tests in `ipc.rs`: bind + send `toggle` / `click-through` / `settings` + stale socket recovery + `0o600` permissions.

2. **CLI & AppLoop Integration (`crates/venu/src/main.rs`, `crates/venu-platform-linux/src/window.rs`):**
   - Support `venu --toggle` and `venu --click-through`:
     - Send command to running instance via `send_control_command`. If running, print confirmation and exit 0. If not running, print clear message and exit 1.
   - Single-instance behavior on normal `venu` or `venu --settings` launch (skip when `--smoke-secs` is passed so automated smoke tests remain isolated if desired, OR handle cleanly — note: if `--smoke-secs` is used, use an isolated smoke socket or bypass single-instance rejection so smoke tests never fail if a live `venu` is running):
     - If another `venu` overlay is already running and user runs `venu` or `venu --settings`, forward `settings` over IPC and exit 0 instead of spawning a duplicate overlay.
   - Wire `ControlServer` polling into `LinuxAppLoop` in `window.rs` to handle `toggle`, `click-through`, and `settings` immediately.

3. **KDE Plasma 6 Global Shortcuts & `.desktop` Actions:**
   - Check `qdbus6 org.kde.kglobalaccel /kglobalaccel` (or `busctl --user introspect org.kde.kglobalaccel /kglobalaccel`) to verify exact available Plasma 6.8 D-Bus methods; if none work without an interactive portal session, keep `hotkeys.rs` clean with a single concise informational log line (instead of repeated multi-line warnings per shortcut) pointing to `venu --toggle` / KDE System Settings.
   - Update `packaging/linux/venu.desktop` with `[Desktop Action Toggle]`, `[Desktop Action ClickThrough]`, and `[Desktop Action Settings]` calling `venu --toggle`, `venu --click-through`, and `venu --settings`.
   - Update `README-LINUX.md` to document `venu --toggle` and `venu --click-through` for KDE Custom Shortcuts.

4. **Verification (`--offline` for cargo):**
   - Run `RUSTFLAGS="-D warnings" cargo test --workspace --offline`.
   - Run `RUSTFLAGS="-D warnings" cargo build --release --offline -p venu`.
   - Run `./target/release/venu --smoke-secs 4` and verify clean exit and `avg_fps < 1.0`.
   - Update `docs/port/parity-ledger.md` (`SYS-03` -> `Verified`, `CTRL-07` updated with CLI/KDE action status).
   - Write `docs/port/phase11-report.md` with exact observed outputs.
