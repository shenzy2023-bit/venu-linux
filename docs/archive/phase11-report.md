# Phase 11 Report: Single-Instance Control IPC, CLI Actions & Global Hotkey Path

## Summary of Changes

1. **Single-Instance & Control IPC (`crates/venu-platform-linux/src/ipc.rs`, exported from `crates/venu-platform-linux/src/lib.rs`):**
   - Implemented `ControlServer` and `send_control_command` over `$XDG_RUNTIME_DIR/venu-control.sock` (fallback `/tmp/venu-control-<uid>.sock`) with `0o600` permissions, 256-byte bounded reads, and 500 ms I/O timeouts.
   - Supported commands: `toggle`, `click-through`, `settings`, and `ping` (replies `ok\n`).
   - `ControlServer::bind_at` checks active instances via `ping`, returns `ControlBindError::AlreadyRunning` if an instance is alive, and safely unlinks/rebinds stale sockets (`ConnectionRefused`).
   - Added 3 unit tests in `ipc.rs`:
     - `resolves_xdg_and_uid_fallback_paths`
     - `bind_sets_0600_permissions_and_handles_commands`
     - `recovers_stale_socket_file`

2. **CLI & `LinuxAppLoop` Integration (`crates/venu/src/main.rs`, `crates/venu-platform-linux/src/window.rs`):**
   - Added `--toggle` and `--click-through` flags in `crates/venu/src/main.rs` sending commands over `send_control_command` (exit `0` on success, exit `1` when no instance is running).
   - Added single-instance forwarding on normal `venu` and `venu --settings` launches (forwarding `settings` to the running instance and exiting `0`, bypassed when `--smoke-secs` is set or `VENU_SETTINGS_CHILD=1` is set by `LinuxAppLoop::open_settings`).
   - Wired `ControlServer` into `LinuxAppLoop` with a Wayland `wl_display.sync` wake callback so `toggle`, `click-through`, and `settings` are handled immediately even when idle. Smoke runs (`--smoke-secs`) bind an isolated `/tmp/venu-control-smoke-<pid>.sock`.

3. **KDE Plasma 6.8.2 Global Shortcuts, `.desktop` Actions & Docs:**
   - Inspected `busctl --user introspect org.kde.kglobalaccel /kglobalaccel` on Plasma 6.8.2: `setForeignShortcut` expects `(asai)` Qt keycodes and `globalShortcutPressed` is not exposed on `/kglobalaccel`, while `org.freedesktop.portal.GlobalShortcuts` requires an interactive portal session.
   - Consolidated hotkey registration failure logging in `crates/venu-platform-linux/src/window.rs` to a single concise informational line pointing to `venu --toggle` / `venu --click-through` in KDE System Settings.
   - Updated `packaging/linux/venu.desktop` with `[Desktop Action Toggle]`, `[Desktop Action ClickThrough]`, and `[Desktop Action Settings]`.
   - Updated `README-LINUX.md` (now merged into [`README.md`](../../README.md)) to document `venu --toggle`, `venu --click-through`, and KDE Custom Shortcuts setup.
   - Updated `docs/port/parity-ledger.md` (`SYS-03` → `Verified`, `CTRL-07` updated with CLI/KDE action status).

---

## Verification Outputs (`--offline`)

### 1. Workspace Tests
Command:
```bash
RUSTFLAGS="-D warnings" cargo test --workspace --offline
```
Observed summary:
- `venu`: 0 unit tests, 0 integration tests (`startup_smoke.rs`)
- `venu-core`: 110 passed; 0 failed; 0 ignored
- `venu-platform-linux`:
  - unit tests: 47 passed; 0 failed; 0 ignored (includes `ipc::tests::resolves_xdg_and_uid_fallback_paths`, `ipc::tests::bind_sets_0600_permissions_and_handles_commands`, `ipc::tests::recovers_stale_socket_file`)
  - `tests/golden_renders.rs`: 9 passed; 0 failed; 0 ignored
  - `tests/renderer_smoke.rs`: 6 passed; 0 failed; 0 ignored
- `venu-platform-win`: 0 passed; 0 failed; 0 ignored

### 2. Release Build
Command:
```bash
RUSTFLAGS="-D warnings" cargo build --release --offline -p venu
```
Observed output:
```text
   Compiling venu-platform-linux v0.6.1 (<repo>/crates/venu-platform-linux)
   Compiling venu v0.6.1 (<repo>/crates/venu)
    Finished `release` profile [optimized] target(s) in 13.71s
```

### 3. 4-Second Smoke Test & CLI Checks
Command:
```bash
./target/release/venu --smoke-secs 4
```
Observed output:
```text
venu 0.6.1 (platform: linux-wayland)
[venu-hotkeys] global shortcuts require an interactive portal session or KDE Custom Shortcuts (`venu --toggle` / `venu --click-through` in System Settings)
venu exited cleanly: frames=2 elapsed=4.05s avg_fps=0.5
```

Command:
```bash
./target/release/venu --toggle; echo "exit=$?"
./target/release/venu --click-through; echo "exit=$?"
```
Observed output:
```text
venu: no running instance found
exit=1
venu: no running instance found
exit=1
```
