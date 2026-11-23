# Venu for Linux (KDE Plasma 6 Wayland)

Floating dynamic notch overlay for Fedora 44 and KDE Plasma 6 Wayland, ported in Rust from [imnakul/venu---Dynamic-Notch-for-Windows](https://github.com/imnakul/venu---Dynamic-Notch-for-Windows) (`v0.6.1`).

Built with `smithay-client-toolkit` (`wlr-layer-shell` + `ext_background_effect_v1`), `tiny-skia`, `cosmic-text`, `zbus`, and `eframe`/`egui`.

<p align="center">
  <img src="docs/images/split-pill.png" alt="Split pill layout with media and stats segments" />
</p>
<p align="center">
  <img src="docs/images/media-expanded.png" alt="Expanded media slide" />
</p>
<p align="center">
  <img src="docs/images/wayland-blur.png" alt="Wayland backdrop blur under the resting notch silhouette" />
</p>

## Features

- **Notch layouts:** Resting pill, 3-segment split pill, and satellite pods beside the notch, driven by spring animations and rendered over `wlr-layer-shell`.
- **13 slides:** Status checklist, Clock, Now Playing (MPRIS2 metadata, artwork, transport, position; the equaliser wave is still a placeholder pending a real peak meter), Notifications (`org.freedesktop.Notifications` + local webhook), Wallpaper preview + Plasma accent extraction, Marquee, multi-provider AI Usage (`Claude`, `Codex`, `Antigravity`, `OpenCode Go` via `codexbar` + `/usage` webhook), System Stats (`sysinfo` + optional NVIDIA NVML + UPower), Focus Timer, Calendar (`.ics` recurrence), Quick Toggles (mic/sound/dark mode/keep awake), Shelf, and in-memory Clipboard history.
- **Languages:** Switchable English (`EN`) and Turkish (`TR`) interface across the notch, tray menu, context menu, and Settings window (`Preferences › Language / Dil`).
- **Themes & border effects:** 6 surface themes (`Dark`, `Light`, `Frosted`, `Transparent`, `Blurred`, `Acrylic`) with `ext_background_effect_v1` blur on KWin, plus 11 border effects (Rainbow, Glass Shine, three Colour Sweeps, Breathe, Aurora, Comet, Neon, Heartbeat, Fire) — 12 entries including Off.
- **Auto-retract:** A full-screen app, or a window within the configured distance, folds the notch into a small tab on the screen edge; hovering or clicking the tab brings it back, and a notification opens it while its toast lasts.
- **Screen overlays:** Click-through Edge Marquee strips on 1–4 screen borders and periodic FlashScreen text/image reminders.
- **Desktop integration:** FreeDesktop StatusNotifierItem tray icon (`ksni`), autostart `.desktop` entry, single-instance control socket, and a separate `--settings` window process (`eframe`/`egui`).

## Installation

### User-space install (no `sudo` required)

Build the release binary first, then run the installer script:

```bash
RUSTFLAGS="-D warnings" cargo build --release --offline -p venu
./packaging/linux/install.sh --dry-run
./packaging/linux/install.sh --enable-service
```

This installs `~/.local/bin/venu`, icon, `.desktop` file, hook scripts under `~/.local/share/venu/hooks/`, and enables `~/.config/systemd/user/venu.service`. Pass `--wire-hooks` (or run `venu --setup-hooks`) to register AI CLI hooks.

To remove user-space files:

```bash
./packaging/linux/uninstall.sh
```

### Building a Fedora RPM

```bash
sudo dnf install rust cargo gcc pkgconf-pkg-config wayland-devel libxkbcommon-devel dbus-devel openssl-devel rpm-build systemd-rpm-macros
git archive --format=tar.gz --prefix=venu-0.6.1/ -o ~/rpmbuild/SOURCES/venu-0.6.1.tar.gz HEAD
rpmbuild -bb packaging/linux/venu.spec
```

### Building from source (Fedora 44)

```bash
sudo dnf install rust cargo gcc pkgconf-pkg-config wayland-devel libxkbcommon-devel dbus-devel openssl-devel
RUSTFLAGS="-D warnings" cargo test --workspace --offline
RUSTFLAGS="-D warnings" cargo build --release --offline -p venu
```

Build without the settings GUI (`eframe`/`egui`) for a smaller overlay binary:

```bash
RUSTFLAGS="-D warnings" cargo build --release --offline --no-default-features -p venu
```

## CLI Usage

```text
venu                          Launch the notch overlay (or open Settings if already running)
venu --settings               Open or focus the Settings window
venu --toggle                 Toggle the notch open/closed on the running instance
venu --click-through          Toggle click-through mode on the running instance
venu --output <NAME>          Bind the notch surface to a specific Wayland output (e.g. DP-1)
venu --smoke-secs <N>         Run for N seconds with isolated temp sockets and exit
venu --setup-hooks            Wire Claude Code, Codex CLI, and Antigravity hooks (creates .venu-bak backups)
  --dry-run                   Preview hook changes without writing files
  --remove                    Remove Venu hooks while keeping existing user settings
```

## Local Webhook & AI CLI Hooks

When notifications are enabled, Venu listens on:

- **Unix domain socket (preferred for local scripts):** `$XDG_RUNTIME_DIR/venu-agent.sock` (fallback `$XDG_CACHE_HOME/venu/venu-agent.sock` → `~/.cache/venu/venu-agent.sock` → `/tmp/venu-<uid>/venu-agent.sock`, `0600` permissions inside a `0700` directory).
- **Local HTTP server:** `http://127.0.0.1:18923` requiring a `0600` bearer token from `$XDG_RUNTIME_DIR/venu-webhook.token` (same fallback chain) via `Authorization: Bearer <token>` or `X-Venu-Token: <token>` on `POST` requests (`/`, `/activity`, `/usage`).

Hook scripts in `scripts/notch-hooks/` (`antigravity-notify.sh`, `claude-activity.sh`, `claude-notify.sh`, `claude-usage.sh`, `cli-notify.sh`, `codex-notify.sh`) use the Unix socket first and fall back to authenticated HTTP via `curl -K -`.

Multi-provider usage polling (`codexbar usage --provider all --format json --json-only`) runs in the background when `codexbar` is installed, keeping existing Claude `statusLine` webhooks working if `codexbar` is absent and suppressing account email metadata. Configure polling intervals and visible providers (`Claude`, `Codex`, `Antigravity`) under **Settings → Slides → AI Usage**.

## Known Wayland Constraints

| Area | Behavior on KDE Plasma 6 Wayland |
|---|---|
| **Foreign drag ignore** | Wayland isolates global pointer button state across foreign surfaces; internal pointer drags are suppressed locally. |
| **Global shortcuts** | `KGlobalAccel.doRegister` is unavailable on Plasma 6.8 and the `GlobalShortcuts` portal requires an interactive session. Bind `venu --toggle` and `venu --click-through` in **KDE System Settings → Keyboard → Shortcuts → Custom Shortcuts** (or use the `.desktop` actions), which signal the running instance over `$XDG_RUNTIME_DIR/venu-control.sock`. |
| **Closed-surface modifier triggers** | `MiddleClick`, `BackButton`, and `ForwardButton` arrive over `wl_pointer`; `CtrlClick`/`AltClick`/`ShiftClick` while collapsed cannot read `wl_keyboard` modifiers because closed surfaces use `KeyboardInteractivity::None`. |
| **Fullscreen detection** | Polls the active window via `org.kde.kwin.Scripting` D-Bus; requires KDE Plasma / KWin. |

## Repository Structure & Upstream Reference

- `crates/venu-core` — Platform-independent state machine, geometry, layout, config, calendar, timers, and `Renderer2D` painter.
- `crates/venu-platform-linux` — Wayland layer-shell loop, `tiny-skia`/`cosmic-text` renderer, D-Bus bridges, IPC/webhook servers, and `egui` Settings UI.
- `crates/venu` — Application entrypoint and CLI parser.
- `crates/venu-platform-win` — **Upstream Windows reference backend.** Retained as a read-only copy; it does **not** compile today (its files still import the pre-split `crate::config` / `crate::notch::state` paths) and no CI job targets Windows. See `docs/port/parity-ledger.md`.

To inspect the full upstream Windows repository locally (ignored by git):

```bash
git clone --branch v0.6.1 --depth 1 https://github.com/imnakul/venu---Dynamic-Notch-for-Windows venu-src
```

## License & Attribution

Licensed under the [MIT License](LICENSE).

- Original Windows project: [`imnakul/venu---Dynamic-Notch-for-Windows`](https://github.com/imnakul/venu---Dynamic-Notch-for-Windows), Copyright (c) 2026 Nakul Srivastava.
- Linux / KDE Plasma Wayland port: Copyright (c) 2026 Venu Linux contributors.
