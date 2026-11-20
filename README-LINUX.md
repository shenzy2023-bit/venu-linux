# Venu for Linux (KDE Plasma 6 Wayland)

A native Wayland port of **Venu Dynamic Notch** targeting Fedora 44 and KDE Plasma 6 Wayland, built with Rust, `smithay-client-toolkit`, `tiny-skia`, `cosmic-text`, and `eframe`/`egui`.

> **MIT License & Attribution**  
> Licensed under the [MIT License](LICENSE), Copyright (c) 2026 Nakul Srivastava.  
> Original Windows project: [`imnakul/venu---Dynamic-Notch-for-Windows`](https://github.com/imnakul/venu---Dynamic-Notch-for-Windows).

---

## Building from Source (Fedora 44)

Install system build dependencies:

```bash
sudo dnf install rust cargo gcc pkgconf-pkg-config \
  wayland-devel libxkbcommon-devel dbus-devel openssl-devel
```

Build the release binary and run the test suite (use `--offline` if dependencies are already cached in `Cargo.lock`/vendor):

```bash
RUSTFLAGS="-D warnings" cargo test --workspace --offline
RUSTFLAGS="-D warnings" cargo build --release --offline -p venu
```

Optional upstream Windows reference clone (read-only, ignored by git):

```bash
git clone --branch v0.6.1 --depth 1 https://github.com/imnakul/venu---Dynamic-Notch-for-Windows venu-src
```

## Installing (User-Space, No `sudo` Required)

Run the user-space installer:

```bash
./packaging/linux/install.sh
```

This installs:
- `~/.local/bin/venu`
- `~/.local/share/icons/hicolor/256x256/apps/venu.png`
- `~/.local/share/applications/venu.desktop`
- `~/.local/share/venu/hooks/*.sh`
- `~/.config/systemd/user/venu.service`

To enable and start the systemd user service immediately:

```bash
./packaging/linux/install.sh --enable-service
```

To preview without modifying any files:

```bash
./packaging/linux/install.sh --dry-run
```

To uninstall:

```bash
./packaging/linux/uninstall.sh
```

## Running Manually

- Launch the notch overlay (or open Settings if already running): `venu`
- Launch / focus the Settings window: `venu --settings`
- Toggle the notch open/closed on a running instance: `venu --toggle`
- Toggle click-through mode on a running instance: `venu --click-through`
- Run a 10-second headless/smoke check: `venu --smoke-secs 10`
- Bind to a specific Wayland output: `venu --output DP-1`
- Wire AI CLI hooks (Claude Code, Codex CLI, Antigravity): `venu --setup-hooks [--dry-run|--remove]`

## Developer Webhook & CLI Hooks

When notifications are enabled, Venu listens on:
- **Unix domain socket (preferred for local scripts):** `$XDG_RUNTIME_DIR/venu-agent.sock` (fallback `$XDG_CACHE_HOME/venu/venu-agent.sock` → `~/.cache/venu/venu-agent.sock` → `/tmp/venu-<uid>/venu-agent.sock`, `0600` permissions).
- **Local HTTP server:** `http://127.0.0.1:18923` protected by a `0600` bearer token stored at `$XDG_RUNTIME_DIR/venu-webhook.token` (same XDG fallback chain). HTTP `POST` requests to `/`, `/activity`, or `/usage` must pass `Authorization: Bearer <token>` or `X-Venu-Token: <token>`.

POSIX bash hook scripts are installed to `~/.local/share/venu/hooks/` (and available in `scripts/notch-hooks/`):
- `antigravity-notify.sh`
- `claude-activity.sh`
- `claude-notify.sh`
- `claude-usage.sh`
- `cli-notify.sh`
- `codex-notify.sh`

Each hook tries the `0600` Unix socket via `curl --unix-socket` first and falls back to authenticated HTTP via `curl -K -` (keeping the bearer token out of process argv).

Example:

```bash
~/.local/share/venu/hooks/cli-notify.sh "Build" "Release build finished"
```

## Known Wayland Differences

Due to Wayland compositor security isolation:
- **Foreign Drag Ignore (`CTRL-03`):** Wayland does not expose global pointer button state or external window/file drags across unrelated client surfaces; internal pointer drags are suppressed locally.
- **Edge Marquee (`MARQUEE-01`):** Implemented via 1–4 click-through `zwlr_layer_shell_v1` edge overlay strips (`EdgeOverlayManager`) alongside the in-panel Marquee slide (`SLIDE-06`).
- **Global Hotkeys (`CTRL-07`):** Plasma 6 Wayland restricts non-portal global shortcut grabbing. Bind `venu --toggle` and `venu --click-through` in **KDE System Settings → Keyboard → Shortcuts → Custom Shortcuts** (or use the `.desktop` actions); both communicate with the running overlay over `$XDG_RUNTIME_DIR/venu-control.sock` (fallback `$XDG_CACHE_HOME/venu/` → `~/.cache/venu/`).
- **Modifier Mouse Triggers (`CTRL-08`):** `MiddleClick`, `BackButton`, and `ForwardButton` triggers arrive directly over `wl_pointer`; `CtrlClick`/`AltClick`/`ShiftClick` while the notch is closed rely on keyboard focus and are constrained by Wayland `KeyboardInteractivity::None`.
