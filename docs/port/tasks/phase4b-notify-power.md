# Task: Phase 4b – Linux Notifications, UPower Battery, Webhook & AI Hooks

Working directory: `/home/efe/project/deneme`
Reference files:
- `crates/venu-core/src/platform.rs` (`NotificationProvider`, `PowerProvider`, `PowerState`)
- `venu-src/src/native_notifications.rs`, `venu-src/src/notch/notify.rs`, `venu-src/src/notch/battery.rs`
- `venu-src/scripts/notch-hooks/` (all existing Windows hook scripts)

## Environment rules
- Always use `--offline` for `cargo` commands.
- **IMPORTANT (parallel workers):** Do NOT modify `Cargo.toml`, `lib.rs`, or `window.rs`! Only create:
  - `crates/venu-platform-linux/src/notifications.rs`
  - `crates/venu-platform-linux/src/power.rs`
  - `crates/venu-platform-linux/src/webhook.rs`
  - `scripts/notch-hooks/*.sh` (Linux equivalents of `venu-src/scripts/notch-hooks/`)
  - `docs/port/phase4b-report.md`

## Steps
1. Read `venu-src/src/notch/notify.rs`, `venu-src/src/notch/battery.rs`, and `venu-src/scripts/notch-hooks/`.
2. Create `notifications.rs` (`LinuxNotificationProvider` implementing `NotificationProvider`):
   - Connect to session D-Bus (`zbus::blocking::Connection::session()`), call `org.freedesktop.DBus.Monitoring.BecomeMonitor` on a dedicated monitoring connection with match rule `"type='method_call',interface='org.freedesktop.Notifications',member='Notify'"` (if `BecomeMonitor` is denied in some sandbox, log the error clearly and fall back gracefully without panicking).
   - Parse `Notify(app_name, replaces_id, app_icon, summary, body, actions, hints, expire_timeout)` into a thread-safe queue (`Vec<CapturedNotification>`) exposed via `pub fn drain_captured(&mut self) -> Vec<CapturedNotification>`.
3. Create `power.rs` (`LinuxPowerProvider` implementing `PowerProvider`):
   - Query `org.freedesktop.UPower` (`GetDisplayDevice` or `/org/freedesktop/UPower/devices/DisplayDevice`, fallback `/sys/class/power_supply/`) for `on_ac`, `battery_percent`, `charging`.
4. Create `webhook.rs`:
   - Inspect `venu-src/src/notch/notify.rs` to match Venu's exact local HTTP webhook port/endpoint & JSON payload format (and/or Unix socket `/tmp/venu-agent.sock` if helpful), running on a background thread (`std::net::TcpListener` on `127.0.0.1:<port>`) with zero external dependencies, feeding incoming alerts/agent events into a queue.
5. Port `venu-src/scripts/notch-hooks/` into `scripts/notch-hooks/` as `.sh` scripts (executable `chmod +x`) for Claude Code, Codex, Antigravity, and generic CLI notifications using `curl` / `nc` against the local webhook.
6. Write `docs/port/phase4b-report.md` summarizing implemented APIs, `Notify` D-Bus testability, and any sandbox limits.
