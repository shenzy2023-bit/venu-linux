# Phase 6a – Security Hardening, Release Build & Performance Report

**Date:** 2026-11-13  
**Workspace:** `/home/efe/project/deneme`  
**Scope:** `crates/venu-platform-linux/src/{webhook.rs,clipboard.rs,autostart.rs,notifications.rs,hotkeys.rs,window.rs}`, `crates/venu-core/src/notch/shelf.rs`

---

## 1. Security Hardening (`defense-in-depth`)

### 1.1 Webhook Server (`crates/venu-platform-linux/src/webhook.rs`, `window.rs`)
- **Unix socket path & `0o600` permissions:**
  - Added `default_unix_socket_path()` (backed by `resolve_unix_socket_path`) which prefers `$XDG_RUNTIME_DIR/venu-agent.sock` when `$XDG_RUNTIME_DIR` is set and non-empty, falling back to `/tmp/venu-agent.sock` (`DEFAULT_UNIX_SOCKET`).
  - Updated `WebhookConfig::default()` and `window.rs` to use `default_unix_socket_path()`.
  - Updated `bind_unix_listener()` to check `std::fs::symlink_metadata(path)` before removing stale socket/symlink entries, and immediately apply `std::fs::Permissions::from_mode(0o600)` via `std::os::unix::fs::PermissionsExt` upon bind (removing the socket if `set_permissions` fails).
- **Request size cap & socket I/O timeouts:**
  - Enforced strict `64 KiB` (`MAX_REQUEST_BYTES = 64 * 1024`) cap without silent truncation:
    - `parse_content_length` now returns `Option<usize>` without clamping, and `read_http_request` immediately rejects requests whose `header_end + content_length > MAX_REQUEST_BYTES` or whose stream exceeds `MAX_REQUEST_BYTES` bytes.
    - Oversized HTTP requests return `413 Payload Too Large` (`{"status":"error","message":"Payload too large"}`); oversized raw JSON payloads on the Unix socket return `{"status":"error","message":"Payload too large"}\n`.
  - Set both `set_read_timeout` and `set_write_timeout` (`SOCKET_IO_TIMEOUT = 2s`) on accepted TCP and Unix streams, plus an overall `MAX_REQUEST_DURATION = 5s` deadline in `read_http_request` to prevent slow-loris clients from stalling the accept loop.
- **Verification:**
  - `webhook::tests::webhook_rejects_oversized_http_payload_with_413` — **PASS**
  - `webhook::tests::webhook_unix_socket_sets_0600_permissions_and_rejects_oversized_payload` — **PASS** (verifies `mode & 0o777 == 0o600`, valid raw JSON delivery, and oversized raw JSON rejection)
  - `webhook::tests::resolve_unix_socket_path_prefers_xdg_runtime_dir` — **PASS**

### 1.2 Clipboard (`crates/venu-platform-linux/src/clipboard.rs`)
- **Size bounding & private/empty filtering:**
  - Added `MAX_CLIPBOARD_BYTES = 1024 * 1024` (1 MiB).
  - Added `sanitize_clipboard_text()` to skip empty, whitespace-only, and `> 1 MiB` entries in `read_text()`.
  - Updated `wl_paste_text()` to stream stdout with `Read::take((MAX_CLIPBOARD_BYTES + 1) as u64)` and kill the child process if output exceeds `1 MiB`, preventing unbounded memory allocation.
  - Added `wl_paste_is_private()` / `is_private_mime_list()` to skip Wayland clipboard entries advertising `x-kde-passwordManagerHint` (case-insensitive).
  - Bounded `write_text()` to reject payloads `> 1 MiB` while preserving empty-string writes (`""`) used to clear the clipboard.
- **Verification:**
  - `clipboard::tests::sanitize_skips_empty_whitespace_and_oversized_entries` — **PASS**
  - `clipboard::tests::detects_private_password_manager_mime_hint` — **PASS**
  - `clipboard::tests::write_text_rejects_oversized_payload` — **PASS**

### 1.3 Autostart & Shelf (`crates/venu-platform-linux/src/autostart.rs`, `window.rs`, `crates/venu-core/src/notch/shelf.rs`)
- **Desktop entry `Exec=` quoting:**
  - Added `escape_desktop_exec_arg()` in `autostart.rs` and used it in `LinuxAutostart::render_desktop_entry()`.
  - Strips `\n`, `\r`, `\0` to prevent `.desktop` key injection, escapes `\`, `"`, `` ` ``, `$` inside double quotes, and doubles `%` as `%%` to prevent freedesktop field-code expansion.
- **Shelf path opening (`xdg-open`):**
  - Audited `LinuxShelfBackend::open` and `reveal` in `window.rs`: both invoke `Command::new("xdg-open").arg(...)` with a discrete argument (never `sh -c`).
  - Added `spawn_xdg_open()` guard to ignore empty/whitespace-only targets and targets containing NUL bytes (`\0`).
- **Verification:**
  - `autostart::tests::desktop_entry_escapes_quotes_shell_metachars_and_newlines` — **PASS**

### 1.4 Notifications & Hotkeys (`notifications.rs`, `hotkeys.rs`)
- Audited `notifications.rs`: `MAX_CAPTURED_QUEUE = 64` bounds the captured notification queue; `BecomeMonitor` failures degrade gracefully.
- Audited `hotkeys.rs`: validates that at least one modifier and a non-empty key are present before D-Bus registration; degrades gracefully when neither `KGlobalAccel` nor an interactive portal session is available.

---

## 2. Test Suite & Release Build

- **Full workspace tests:**
  - Command: `RUSTFLAGS="-D warnings" cargo test --workspace --offline`
  - Result: **151 passed, 0 failed, 0 warnings** (`venu_core`: 102, `venu_platform_linux` lib: 36, `golden_renders`: 7, `renderer_smoke`: 6).
- **Release build:**
  - Command: `RUSTFLAGS="-D warnings" cargo build --release --offline -p venu`
  - Result: **Succeeded with 0 warnings** (1m 59s).
  - Binary path: `./target/release/venu`
  - Binary size: **33,061,128 bytes** (~31.53 MiB / `32M` in `ls -lh`).

---

## 3. Release Performance Measurement (`--smoke-secs 15`)

Measured under Wayland (`WAYLAND_DISPLAY=wayland-1`, `DISPLAY=:0`, `SC_CLK_TCK=100`) running `./target/release/venu --smoke-secs 15` and sampling `/proc/<pid>/stat` and `/proc/<pid>/status` (`VmRSS`) at 1s intervals:

| Metric | Startup (`t=1s`) | Steady / Resting (`t=2s..14s`) | End (`t=15s`) |
| --- | --- | --- | --- |
| **VmRSS** | 65.65 MiB (67,224 kB) | 65.65 – 65.78 MiB (67,224 – 67,356 kB) | 65.34 MiB (66,912 kB) |
| **CPU %** | 74.99% | 76.98% – 78.98% | 75.99% |

- **Frame pacing & exit:**
  - `venu exited cleanly: frames=15841 elapsed=15.00s avg_fps=1056.0` (exit code `0`).
  - Note: While RSS is compact (~65.7 MiB) and stable with no memory growth, the Wayland loop currently renders unthrottled at ~1,056 FPS (~77% of one CPU core) during the smoke run; throttling idle/resting redraws to `wl_surface.frame` callbacks or a target refresh cap is a clear follow-up optimization.

---

## 4. Remaining Runtime Items

- **Global Shortcuts Portal / KGlobalAccel:**
  - During the live Wayland run, `venu` logged:
    `KGlobalAccel.doRegister unavailable: org.freedesktop.DBus.Error.UnknownMethod: No such method 'doRegister' in interface 'org.kde.KGlobalAccel' at object path '/kglobalaccel' (signature '(ssss)'); org.freedesktop.portal.GlobalShortcuts (v2) requires an interactive portal session; configure shortcuts in your desktop environment or run under KDE KGlobalAccel`.
  - Supporting `org.freedesktop.portal.GlobalShortcuts` (`CreateSession` / `BindShortcuts` / `Activated` signal) with an interactive user approval prompt remains a runtime desktop-integration item.
