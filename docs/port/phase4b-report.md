# Phase 4b Report – Linux Notifications, UPower Battery, Webhook & AI Hooks

## Implemented Files

- `crates/venu-platform-linux/src/notifications.rs`
  - `LinuxNotificationProvider` implementing `venu_core::platform::NotificationProvider` (`is_supported`, `set_enabled`, `set_toast_duration_secs`, `poll`) plus `drain_captured(&mut self) -> Vec<CapturedNotification>`.
  - `CapturedNotification` struct capturing `app_name`, `replaces_id`, `app_icon`, `summary`, `body`, `actions`, `urgency` (parsed from the `urgency` hint), `expire_timeout`, and `timestamp_secs`.
  - Connects to the session D-Bus (`zbus::blocking::Connection::session()`) on a dedicated background thread and calls `org.freedesktop.DBus.Monitoring.BecomeMonitor` with match rule `"type='method_call',interface='org.freedesktop.Notifications',member='Notify'"`.
  - If `BecomeMonitor` is denied or the session bus is unavailable, logs the error to stderr, sets `supported` to `false`, and degrades gracefully without panicking.

- `crates/venu-platform-linux/src/power.rs`
  - `LinuxPowerProvider` implementing `venu_core::platform::PowerProvider` (`power_state(&self) -> PowerState`), with a 2-second TTL cache and explicit `refresh(&self) -> PowerState`.
  - Queries `org.freedesktop.UPower` on the system D-Bus (`GetDisplayDevice`, fallback `/org/freedesktop/UPower/devices/DisplayDevice`, `OnBattery` property, and `org.freedesktop.UPower.Device` properties `Type`, `IsPresent`, `Percentage`, `State`).
  - Falls back to `/sys/class/power_supply/` (`Mains`/`AC`/`USB` `online` and `Battery` `present`/`capacity`/`status`) when UPower is unavailable.

- `crates/venu-platform-linux/src/webhook.rs`
  - `WebhookServer`, `WebhookConfig`, `WebhookEvent`, and `ActivityState` with zero external dependencies (pure `std` + `venu_core::notch::notify::NotificationLevel`).
  - Binds `127.0.0.1:<port>` (default `DEFAULT_WEBHOOK_PORT = 18923`, plus optional Unix domain socket `/tmp/venu-agent.sock`), matching Venu's HTTP endpoints:
    - `OPTIONS *` (`204 No Content` CORS preflight)
    - `GET *` (`200 OK` status JSON)
    - `POST /activity` (`start`/`running` and `stop`/`done`/`idle`)
    - `POST /usage` (`context_used_pct`, `cost_usd`, `rate_5h_pct`, `rate_5h_resets_at`, `rate_7d_pct`, `rate_7d_resets_at`)
    - `POST /` (notification alerts with `app`, `title`, `body`/`message`, `level`, `duration`)
  - Includes a self-contained dependency-free JSON object parser and exposes `drain_events(&self) -> Vec<WebhookEvent>`.

- `scripts/notch-hooks/` (all executable `chmod +x`)
  - `antigravity-notify.sh` (Antigravity `Stop` hook, outputs `{}`)
  - `claude-activity.sh` (Claude Code `UserPromptSubmit` hook -> `/activity`)
  - `claude-notify.sh` (Claude Code `Notification`/`Stop` hook -> `/`)
  - `claude-usage.sh` (Claude Code `statusLine` hook -> `/usage` + formatted status line)
  - `codex-notify.sh` (Codex CLI `notify` hook -> `/`)
  - `cli-notify.sh` (generic CLI notification helper using `curl` with `nc` fallback)

## `Notify` D-Bus Testability & Sandbox Limits

- **Unit-tested in isolation:** `notifications.rs` unit tests verify `Notify` tuple + `urgency` hint parsing and bounded queue draining (`2 passed`). `power.rs` unit tests verify UPower property mapping (charging battery and desktop without battery) and `/sys/class/power_supply/` directory fallback (`3 passed`). `webhook.rs` integration test binds `127.0.0.1:0` and exercises `GET`, `OPTIONS`, `POST /activity`, `POST /usage`, and `POST /` end-to-end (`1 passed`).
- **D-Bus `BecomeMonitor` in sandboxes:** Many container/Flatpak/restricted D-Bus environments restrict `org.freedesktop.DBus.Monitoring.BecomeMonitor` to privileged/unsandboxed session clients (`org.freedesktop.DBus.Error.AccessDenied`), or have no running `dbus-daemon` session bus. `LinuxNotificationProvider` handles both cases by logging the failure and setting `is_supported() == false` without panicking. Live `Notify` capture requires an unsandboxed desktop D-Bus session (e.g. `dbus-run-session` or host desktop session with `notify-send`).
- **Workspace constraints:** Per task rules, `Cargo.toml`, `crates/venu-platform-linux/src/lib.rs`, and `crates/venu-platform-linux/src/window.rs` were not modified; the new modules are ready to be wired into `lib.rs` in the integration phase.
