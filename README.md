# Venu for Linux (KDE Plasma 6 Wayland)

[![Rust](https://img.shields.io/badge/Rust-1.89%2B-A72145?style=flat-square&logo=rust&logoColor=white)](Cargo.toml)
[![Platform](https://img.shields.io/badge/Platform-Fedora%2044%20%C2%B7%20KDE%20Plasma%206%20Wayland-1D6FA5?style=flat-square&logo=kde&logoColor=white)](docs/port/adr-001-shell-type.md)
[![License](https://img.shields.io/badge/License-MIT-2EA44F?style=flat-square)](LICENSE)
[![Tests](https://img.shields.io/badge/Tests-562%20passing-2EA44F?style=flat-square)](docs/port/parity-ledger.md)

> [!NOTE]
> **Original project and attribution.** Venu was created by **Nakul Srivastava
> ([@imnakul](https://github.com/imnakul))**, who owns and maintains
> **[imnakul/venu---Dynamic-Notch-for-Windows](https://github.com/imnakul/venu---Dynamic-Notch-for-Windows)**
> at `v0.6.1`. This repository is an independent, community-built Rust port of that design for
> **Linux / KDE Plasma 6 Wayland**. It is not an official upstream release. The design, interaction
> model and feature set are his work; this port reimplements them against Wayland APIs. The upstream
> copyright line is preserved in [`LICENSE`](LICENSE).

Venu draws a dynamic notch at the top of the screen: a resting pill that opens into a panel of live
slides, grows satellite pods when something is happening, and folds itself into a tab when a window
or full-screen app takes that space. This port targets Fedora 44 with KDE Plasma 6 Wayland and is
built on `smithay-client-toolkit` (`wlr-layer-shell` + `ext_background_effect_v1`), `tiny-skia`,
`cosmic-text`, `zbus`, and `eframe`/`egui`.

## Visual showcase

| Split pill | Expanded Now Playing |
|:--:|:--:|
| <img src="docs/images/split-pill.png" width="600" alt="Three-segment split pill resting at the top of the screen" /> | <img src="docs/images/media-expanded.png" width="600" alt="Expanded Now Playing slide with artwork, transport controls and an audio meter" /> |
| Media, clock and stats sharing one resting pill; the bars beside the title are the `parec` meter. | MPRIS2 artwork, transport and a drag-to-seek bar. |

<p align="center">
  <img src="docs/images/wayland-blur.png" width="480" alt="Resting notch over a blurred Wayland backdrop" />
  <br />
  <sub>The resting notch over a patterned backdrop, exercising <code>ext_background_effect_v1</code>.</sub>
</p>

| Plugin panel | Plugin error card |
|:--:|:--:|
| <img src="docs/port/spikes/golden/golden_plugin_panel.png" width="600" alt="Monochrome plugin panel rendered with Venu's native widgets" /> | <img src="docs/port/spikes/golden/golden_plugin_error.png" width="600" alt="Plugin failure card with Retry and Disable buttons" /> |
| A plugin panel drawn from the declarative Widget IR, in Venu's own type ramp and grayscale contrast. | A failing plugin gets a native card with **Retry** and **Disable**. |

Both plugin faces are deterministic golden renders from the test suite
(`docs/port/spikes/golden/`), not screenshots of a desktop session.

## Table of contents

- [Features](#features)
  - [Notch layouts and auto-retract](#notch-layouts-and-auto-retract)
  - [13 built-in slides](#13-built-in-slides)
  - [Modular plugin system](#modular-plugin-system)
  - [Themes and border effects](#themes-and-border-effects)
  - [Bilingual interface (EN / TR)](#bilingual-interface-en--tr)
  - [Screen overlays](#screen-overlays)
  - [Desktop integration](#desktop-integration)
- [Modular plugin system quickstart](#modular-plugin-system-quickstart)
- [Installation](#installation)
- [CLI usage](#cli-usage)
- [Local webhook, push plugins and AI CLI hooks](#local-webhook-push-plugins-and-ai-cli-hooks)
- [Architecture and repository structure](#architecture-and-repository-structure)
- [Known Wayland constraints, known gaps and measured idle cost](#known-wayland-constraints-known-gaps-and-measured-idle-cost)
- [License and credits](#license-and-credits)

## Features

### Notch layouts and auto-retract

- **Resting pill** — a compact surface fused to the top edge of the monitor, anchored through
  `wlr-layer-shell`, with spring-driven open/close animation.
- **3-segment split pill** — when enabled, the resting pill splits into the current face plus a fixed
  face on each side (`split.left`, `split.right`; defaults are Clock and Stats). Hovering a side
  segment opens the panel directly on that slide.
- **Satellite pods** — up to two live-activity pills that bud off either side of the notch and merge
  back when the activity ends. Pods can be earned by a coding agent reporting work over
  `/activity`, the focus timer, an imminent calendar event, or playing media.
- **Auto-retract tab** — a full-screen app, or a window within the configured distance, folds the
  notch into a small tab on the screen edge. Hover or click reveals it again, and a notification
  opens it for the duration of its toast. With `input.hover_in_fullscreen` off, a full-screen app
  empties the surface entirely ("silent screen").

### 13 built-in slides

| Slide | What it shows |
|---|---|
| **Status** | Split view: what today is about, and today's short list. |
| **Clock** | Oversized clock and date. |
| **Moving text (marquee)** | Scrolling marquee inside the notch. |
| **Wallpaper** | Wallpaper preview with Plasma accent-colour extraction. |
| **Now Playing** | MPRIS2 title, artist, artwork and transport; a click/drag seek bar; an equaliser driven by a real `parec` peak meter that rests when audio stops. |
| **Notifications** | `org.freedesktop.Notifications` plus the local webhook; closes and `replaces_id` updates are tracked, and opening the slide clears the unread dot. |
| **AI Usage** | Claude, Codex, Antigravity and OpenCode Go limits and cost, fed by `codexbar` and the `/usage` webhook. |
| **Stats** | CPU, memory and battery via `sysinfo` and UPower; GPU via NVIDIA NVML, falling back to AMD DRM sysfs. |
| **Focus Timer** | Pomodoro countdown with breaks. |
| **Calendar** | Upcoming events from an `.ics` feed, including recurrence. |
| **Quick Toggles** | Microphone, sound, dark mode and keep-awake switches. |
| **Shelf** | Pinned files, folders, apps and scripts with real image and `.desktop` icons resolved through the XDG icon themes; accepts `text/uri-list` drops and never copies the files. |
| **Clipboard** | Opt-in, in-memory text history — one click to copy an entry again. |

Slides are reorderable in Settings. Clipboard is off in the default deck; its history is opt-in and
memory-only.

### Modular plugin system

A plugin is a folder with a `plugin.json` and an executable entry script. Venu writes one JSON
request to its stdin and reads one JSON response back. The plugin never draws: it describes a pill, a
satellite pod, a panel of widgets and an optional toast, and Venu renders that through its own
declarative Widget IR — same type ramp, hairlines and grayscale contrast in every theme, so a plugin
cannot forge Venu's chrome and cannot look foreign in Light or Frosted.

- **`poll` mode** — Venu runs the entry once per `interval_secs` and reads the reply.
- **`push` mode** — the plugin runs on its own and POSTs replies to `/plugin/<id>` on the local
  socket or webhook.
- **Hot reload** — both plugin folders are watched; a new or edited folder appears without a restart.
  `venu --plugins reload` forces a re-scan.
- **Live settings form** — a manifest's `settings_schema` (text, select, number, bool) becomes a form
  under **Settings → Plugins**, and the answers arrive in the request's `settings` object.
- **CLI management** — `venu --plugins list|reload|enable <id>|disable <id>|new <id>`.

The full contract is in [`docs/plugins.md`](docs/plugins.md), with a Turkish walkthrough in
[`docs/PLUGIN_GUIDE.md`](docs/PLUGIN_GUIDE.md).

### Themes and border effects

Six surface treatments: `Dark`, `Light`, `Frosted`, `Transparent`, `Blurred` and `Acrylic`. Frosted,
Blurred and Acrylic request compositor blur through `ext_background_effect_v1`; on a compositor
without that protocol they render as flat translucency.

Eleven border animations, plus Off: **Rainbow border**, **Glass reflection**, three colour sweeps
(left→right, right→left, there and back), **Breathing glow**, **Aurora**, **Comet**, **Neon sign**,
**Heartbeat** and **Fire**. Each effect has its own interval, duration, scope and colour.

### Bilingual interface (EN / TR)

English and Turkish are switchable across the notch, tray menu, context menu and Settings window
under **Preferences › Window → Language**. Slide names, plugin names and descriptions, and plugin
error cards follow the selected language.

### Screen overlays

- **Edge Marquee** — click-through strips on 1–4 screen borders with scrolling text, sized and
  coloured independently of the notch.
- **FlashScreen** — periodic text or image reminders drawn over the current screen.

### Desktop integration

- FreeDesktop StatusNotifierItem tray icon through `ksni`, with a context menu for toggle notch,
  Settings, pin open, click-through, reset controls and quit.
- Opt-in XDG autostart: **Preferences › Startup → Launch on startup** writes
  `~/.config/autostart/venu.desktop` with `X-KDE-autostart-after=panel`.
- A single-instance control socket at `$XDG_RUNTIME_DIR/venu-control.sock`; `--toggle`,
  `--click-through` and `--settings` signal the running overlay instead of starting a second one.
- The Settings window runs in its own process (`eframe`/`egui`), so closing it never closes the
  overlay.
- **Preferences › Storage** exports the whole configuration to JSON, imports one back (validated and
  clamped), and resets to defaults while keeping the interface language.

## Modular plugin system quickstart

```bash
# 1. Scaffold a plugin in ~/.config/venu/plugins/my-widget (manifest + executable run.sh)
venu --plugins new my-widget

# 2. See what discovery finds, and where each plugin lives
venu --plugins list

# 3. Make the running overlay re-scan the plugin folders
venu --plugins reload

# 4. Switch it on or off without deleting anything
venu --plugins enable my-widget
venu --plugins disable my-widget
```

A `poll` plugin is a script that reads one request from stdin and prints one response. A `push`
plugin starts once and posts the same response JSON itself:

```bash
curl --unix-socket "$XDG_RUNTIME_DIR/venu-agent.sock" \
     -X POST http://localhost/plugin/my-widget \
     -H 'Content-Type: application/json' \
     -d '{"api_version":1,"pill":{"title":"Build","badge":"ok"}}'
```

Over TCP the same endpoint needs the token (`X-Venu-Token` or a Bearer header) because the socket is
owner-only while `127.0.0.1:18923` is not.

- Step-by-step guide (Turkish): [`docs/PLUGIN_GUIDE.md`](docs/PLUGIN_GUIDE.md)
- Manifest, Widget IR, icons and protocol reference: [`docs/plugins.md`](docs/plugins.md)
- Working examples: [`system-pulse`](examples/plugins/system-pulse) (POSIX shell) and
  [`weather-demo`](examples/plugins/weather-demo) (Python 3)

Both examples are exercised by `crates/venu/tests/plugin_examples.rs`.

## Installation

### User-space install (no `sudo`)

Build the release binary, preview the install, then run it:

```bash
RUSTFLAGS="-D warnings" cargo build --release --locked --offline -p venu

./packaging/linux/install.sh --dry-run
./packaging/linux/install.sh --enable-service
```

The installer writes:

- `~/.local/bin/venu`
- six icon sizes (`512` down to `32` px, produced with ImageMagick when `magick`/`convert` exists)
- `~/.local/share/applications/venu.desktop`
- `~/.local/share/metainfo/venu.metainfo.xml`
- `~/.local/share/licenses/venu/LICENSE`
- the hook scripts under `~/.local/share/venu/hooks/`
- `~/.config/systemd/user/venu.service` (`--enable-service` enables and starts it)

Add `--wire-hooks` (or run `venu --setup-hooks` afterwards) to register the AI CLI hooks. Both write
`.venu-bak` backups first.

To remove everything again:

```bash
./packaging/linux/uninstall.sh
```

The uninstaller removes the binary, unit, desktop and autostart entries, icon sizes, AppStream
metadata, `LICENSE` and the hook directory, and unwires the AI hooks while the binary still exists —
so `~/.claude` and `~/.codex` return to their previous state.

### Fedora RPM

```bash
sudo dnf install rust cargo gcc clang pkgconf-pkg-config wayland-devel \
    libxkbcommon-devel dbus-devel openssl-devel rpm-build systemd-rpm-macros

mkdir -p ~/rpmbuild/SOURCES
git archive --format=tar.gz --prefix=venu-0.6.1/ \
    -o ~/rpmbuild/SOURCES/venu-0.6.1.tar.gz HEAD

rpmbuild -bb packaging/linux/venu.spec
```

The spec runs the test suite in `%check`, ships `%license` and the AppStream metainfo, and derives
the smaller icon sizes only when ImageMagick is available (it is deliberately not a
`BuildRequires`). A host without it still builds with the single 512×512 icon.

### Build from source (Fedora 44)

```bash
sudo dnf install rust cargo clippy rustfmt gcc pkgconf-pkg-config wayland-devel \
    libxkbcommon-devel dbus-devel openssl-devel

RUSTFLAGS="-D warnings" cargo test --locked --offline --workspace
RUSTFLAGS="-D warnings" cargo build --release --locked --offline -p venu
```

The baseline is **562 tests**: core 262, linux 245, golden 31, renderer 7, e2e 6, plugin examples 2,
CLI 9. Golden renders compare pixel-for-pixel and only regenerate with `UPDATE_GOLDEN=1`.

For a smaller overlay binary without the `eframe`/`egui` Settings window:

```bash
RUSTFLAGS="-D warnings" cargo build --release --no-default-features --locked --offline -p venu
```

That build has no graphical Settings window (`--settings` reports the reason); edit
`~/.config/venu/config.json` directly, or rebuild with the default features.

## CLI usage

| Command | What it does |
|---|---|
| `venu` | Launch the notch overlay; if an instance is already running, forward a Settings request instead. |
| `venu --settings` | Open or focus the Settings window. |
| `venu --toggle` | Toggle the notch open/closed on the running instance. |
| `venu --click-through` | Toggle click-through mode on the running instance. |
| `venu --output <NAME>` | Bind the notch surface to a specific Wayland output, e.g. `DP-1`. |
| `venu --smoke-secs <N>` | Run for N seconds with isolated temporary sockets and exit. |
| `venu --plugins list` | List installed plugins and where discovery found them. |
| `venu --plugins reload` | Ask the running instance to re-scan the plugin folders. |
| `venu --plugins enable <id>` | Switch an installed plugin on. |
| `venu --plugins disable <id>` | Switch an installed plugin off. |
| `venu --plugins new <id>` | Scaffold a starter plugin in `~/.config/venu/plugins/<id>`. |
| `venu --setup-hooks` | Wire Claude Code, Codex CLI and Antigravity hooks (creates `.venu-bak` backups). |
| `venu --setup-hooks --dry-run` | Preview the hook changes without writing files. |
| `venu --setup-hooks --remove` | Remove Venu's hook entries and keep the rest of the user's settings. |

The control socket also answers `venu --toggle` and `venu --click-through`, so both can be bound in
**KDE System Settings → Keyboard → Shortcuts → Custom Shortcuts** without a second Venu process.

## Local webhook, push plugins and AI CLI hooks

The overlay starts two local endpoints (they are independent of whether notch toasts are enabled):

- **Unix domain socket:** `$XDG_RUNTIME_DIR/venu-agent.sock`, `0600` inside a `0700` directory.
  Falls back to `$XDG_CACHE_HOME/venu/` → `~/.cache/venu/` → `/tmp/venu-<uid>/`. No token is needed
  because the socket is owner-only.
- **Local HTTP server:** `http://127.0.0.1:18923`, requiring the `0600` token from
  `$XDG_RUNTIME_DIR/venu-webhook.token` (same fallback chain) as `Authorization: Bearer <token>` or
  `X-Venu-Token: <token>` on every `POST`.

Routes:

| Route | Body |
|---|---|
| `POST /` | A notification: app, title, body, level, duration. |
| `POST /activity` | Agent activity: `{"app": "...", "state": "start"\|"stop"}`. |
| `POST /usage` | A Claude Code `statusLine` usage snapshot. |
| `POST /plugin/<id>` | A push-mode plugin's own response JSON. The id must pass the same rules as a manifest id. |

Hook scripts in [`scripts/notch-hooks`](scripts/notch-hooks) use the Unix socket first and fall back
to authenticated HTTP via `curl -K -`:

- `claude-notify.sh`, `claude-activity.sh`, `claude-usage.sh`
- `codex-notify.sh`
- `antigravity-notify.sh`
- `cli-notify.sh` (generic)

When `codexbar` is installed, multi-provider usage polling
(`codexbar usage --provider all --format json --json-only`) runs in the background and feeds the AI
Usage slide. Without `codexbar`, existing Claude `statusLine` webhooks keep working; account email
metadata is suppressed either way. Polling intervals and visible providers
(`Claude`, `Codex`, `Antigravity`, `OpenCode Go`) live under **Settings → Slides → AI Usage**.

## Architecture and repository structure

| Path | Role |
|---|---|
| `crates/venu-core` | Platform-independent logic: config, geometry, layout, spring animation, calendar, timers, i18n, plugin manifests/protocol/store, notification state, DND parsing, and the `Renderer2D` painter. No OS APIs. |
| `crates/venu-platform-linux` | The Linux backend: `wlr-layer-shell` window loop, `tiny-skia`/`cosmic-text` renderer, D-Bus bridges, IPC and webhook servers, `ksni` tray, hotkeys, plugin host, usage poller, and the optional `egui` Settings UI (`settings-ui` feature). |
| `crates/venu` | Binary entry point and CLI parser; selects the backend by target OS. |
| `crates/venu-platform-win` | **Read-only Windows reference backend.** The crate root is `#![cfg(target_os = "windows")]`, so on Linux it builds as an empty crate with zero tests and no CI job exercises it. Its sources are stale relative to the workspace split (they still import pre-split `crate::config` / `crate::notch::state` paths), so enabling it on Windows would not build. Kept as behavioural reference only. |
| `examples/plugins` | Runnable reference plugins (`system-pulse`, `weather-demo`) and the manifest/response contract used by the integration test. |
| `packaging/linux` | `install.sh`, `uninstall.sh`, `.desktop` entry, systemd user unit, AppStream metainfo and the RPM spec. |
| `scripts/notch-hooks` | POSIX bash hooks that turn Claude Code / Codex / Antigravity events into notch activity and toasts. |
| `docs/port` | Architecture decision record, inventory, parity ledger, known gaps, live QA records and deterministic golden PNGs. |
| `venu-src/` | Nested, git-ignored clone of the upstream Windows repository at `v0.6.1`. Read-only reference. |

To recreate the upstream reference locally:

```bash
git clone --branch v0.6.1 --depth 1 \
    https://github.com/imnakul/venu---Dynamic-Notch-for-Windows venu-src
```

## Known Wayland constraints, known gaps and measured idle cost

These are protocol boundaries and unfinished edges, not missing polish. The full list, with the file
that proves each entry, is in [`docs/port/known-gaps.md`](docs/port/known-gaps.md); coverage is
tracked in [`docs/port/parity-ledger.md`](docs/port/parity-ledger.md).

### Wayland constraints

| Area | Behaviour on KDE Plasma 6 Wayland |
|---|---|
| **Global shortcuts** | `KGlobalAccel.doRegister` is unavailable on Plasma 6.8, and the `GlobalShortcuts` portal only attaches to shortcuts that are already bound. The Settings **Bind…** button can raise the portal dialog (a human must answer it); otherwise bind `venu --toggle` and `venu --click-through` as KDE Custom Shortcuts. |
| **Closed-surface modifier triggers** | `MiddleClick`, `BackButton` and `ForwardButton` arrive over `wl_pointer`; `Ctrl`/`Alt`/`Shift`+click cannot open the closed notch because closed surfaces use `KeyboardInteractivity::None` and never receive `wl_keyboard.modifiers`. |
| **Click outside to close** | A layer-shell surface never receives the outside click. Dismissal uses `Esc`, the leave delay, or the notch's own affordances. |
| **Foreign drag state** | Wayland isolates global pointer-button state across surfaces, so the notch can open under the cursor during another app's drag. Internal drags are suppressed locally. |
| **Full-screen detection** | Polls the active window through `org.kde.kwin.Scripting` D-Bus; this path is KDE Plasma / KWin specific. |

### Known gaps

| Area | Behaviour today |
|---|---|
| **Shelf drag-and-drop** | Implemented (`text/uri-list` is parsed, paths are pinned and the Shelf opens), but KWin's delivery of a drop to a layer-shell surface still needs a live desktop pass. Paths can always be added under **Settings › Slides › Shelf**. |
| **Shelf *Copy*** | Puts the file on the clipboard as `text/uri-list`, a real file copy. There is no bitmap/PNG flavour, so an image pastes as a file rather than a picture. |
| **Notification actions** | Freedesktop action buttons are never rendered; the detail view only acknowledges and dismisses. Upstream Windows toasts have no actions either, so this is an unwired Linux extra, not a regression. |
| **Backdrop** | Compositor blur only (`ext_background_effect_v1`); there is no desktop capture, so blur strength is not configurable and non-KWin compositors render flat translucency. |
| **Screen-capture exclusion** | Impossible on Wayland: the notch appears in other apps' screenshots and recordings. Hiding or quitting Venu is the only way to keep it out. |
| **Release signatures** | The release workflow builds the RPM and tarball and publishes `SHA256SUMS`, but signs assets only when the repository's GPG secrets are configured — unsigned by default. |

### Measured idle cost

On the test machine (1920×1080, scale 1, one monitor), a 60 s sample with the notch resting measured
**0.333 % CPU, 91.5 MB RSS and 44 threads**; a folded 60 s sample measured **0.283 % CPU, 89.7 MB RSS
and 43 threads**, and a folded 20 s sample **0.200 % CPU**. A 20 s soak reported CPU min 0.00 / avg
0.17 / max 0.50 % with 44 KiB of RSS growth.

The upstream "0.0 % CPU resting" figure is not reproduced here: the background `codexbar` usage
poller dominates the average. These numbers are quoted from
[`docs/port/live-qa.md`](docs/port/live-qa.md), not estimated.

## License and credits

Licensed under the [MIT License](LICENSE).

- **Original project, design and Windows implementation:** Nakul Srivastava
  ([@imnakul](https://github.com/imnakul)) —
  [`imnakul/venu---Dynamic-Notch-for-Windows`](https://github.com/imnakul/venu---Dynamic-Notch-for-Windows),
  `v0.6.1`. Copyright (c) 2026 Nakul Srivastava.
- **Linux / KDE Plasma 6 Wayland port:** Venu Linux contributors. Copyright (c) 2026 Venu Linux
  contributors.

The port depends on the work of the Wayland, Smithay, tiny-skia, cosmic-text, zbus, `ksni` and egui
projects. Their licenses apply to those components.
