# AGENTS.md — Venu (Linux / KDE Plasma 6 Wayland port)

Venu is a "Dynamic Notch" overlay. Upstream is the Windows app
(`imnakul/venu---Dynamic-Notch-for-Windows`, MIT). This repo is a Rust port
targeting **Fedora 44 + KDE Plasma 6 Wayland**. The upstream Windows source is
kept as a read-only reference in `venu-src/` (nested git clone, tag v0.6.1).

## Layout

| Path | Role |
|---|---|
| `crates/venu-core` | Platform-independent logic: `config/` (`mod`, `edge`, `features`, `flash`, `input`, `notch`), `i18n.rs` (EN/TR notch, menu, tray, Settings strings incl. `PluginSettingsStrings`), `notch/*` (including `usage.rs` multi-provider store, `paint/{usage,plugin}.rs` and `geom.rs::shape_scanline_rects`), `plugin/{manifest,protocol,store}.rs` (plugin API: manifest validation, widget IR, poll registry), `dnd.rs` (`text/uri-list`), `launch.rs` (`validate_open_target`), calendar, timers, flash/edge math. No OS APIs. |
| `crates/venu-platform-linux` | Linux backend: layer-shell window (`window/{mod,layer,pointer,keyboard,menu,helpers,dnd,damage,session_lock}.rs`), tiny-skia/cosmic-text renderer, optional egui Settings (`gui/mod.rs`, `gui/page_*.rs` incl. `page_usage.rs` and `page_plugins.rs`, `gui/control_pages.rs`, gated by `settings-ui` feature), `plugin_host.rs` (discovery, sandboxed execution, poll scheduling), `shelf_icons.rs`, D-Bus media/notifications/power/tray, webhook + IPC + `runtime_dir.rs`, `usage_poller.rs` (`codexbar`), hotkeys, flash, edge overlay, hook wiring. |
| `crates/venu-platform-win` | Windows backend (Win32/D2D/WinRT). Compiles only on Windows; reference for parity. Do not edit for Linux work. |
| `crates/venu` | Binary. Selects the backend by `cfg(target_os)`, parses CLI flags, forwards `settings-ui` feature (`default = ["settings-ui"]`). |
| `packaging/linux` | `install.sh`, `uninstall.sh`, `.desktop`, systemd user unit, single RPM spec (`packaging/linux/venu.spec`). |
| `scripts/notch-hooks` | POSIX bash hooks for Claude Code / Codex / Antigravity → webhook. |
| `examples/plugins` | Runnable reference plugins (`system-pulse`, `weather-demo`) plus the manifest/response contract in `docs/plugins.md`; `crates/venu/tests/plugin_examples.rs` feeds both through `execute_plugin_once`. |
| `docs/port` | Architecture (`adr-001`), inventory, `parity-ledger.md`, golden PNGs (`docs/archive/` holds archived phase reports). |
| `venu-src/` | Upstream Windows code. Read-only. |

## Build / test / run

```bash
sudo dnf install rust cargo clippy rustfmt gcc pkgconf-pkg-config wayland-devel libxkbcommon-devel dbus-devel openssl-devel
cargo fmt --all -- --check
cargo clippy --locked --offline --workspace --all-targets -- -D warnings
cargo clippy --locked --offline -p venu --no-default-features --all-targets -- -D warnings
RUSTFLAGS="-D warnings" cargo test --locked --offline --workspace
RUSTFLAGS="-D warnings" cargo build --release --locked --offline -p venu
RUSTFLAGS="-D warnings" cargo build --release --no-default-features --locked --offline -p venu # headless runtime without egui Settings UI
target/release/venu --smoke-secs 5     # headless-ish smoke run, exits by itself
./packaging/linux/install.sh --dry-run # then without flag; --enable-service for systemd
```

Expected baseline: all **562 tests** pass (`core 262`, `linux 245`, `golden 31`, `renderer 7`, `e2e 6`, `plugin examples 2`, `CLI 9`; `startup_smoke` 0; with `--no-default-features`: `linux 221`).
Root `Cargo.toml` enables `[profile.release]` (`lto = "thin"`, `codegen-units = 1`, `strip = true`, `panic = "abort"`).

CLI: `venu`, `--settings`, `--toggle`, `--click-through`, `--output <name>`,
`--smoke-secs N`, `--setup-hooks [--dry-run|--remove]`.

## Rules for agents

1. Put logic in `venu-core` when it has no OS dependency, and unit-test it there. Platform crates should only do I/O, rendering and protocol glue.
2. Keep Linux and Windows backends behaviourally in sync. `venu-platform-win` is gated to Windows at
   the crate root (`#![cfg(target_os = "windows")]`), so on Linux it compiles as an empty crate
   (`cargo check -p venu-platform-win --offline` is clean) and no CI job exercises it. Its sources are
   stale relative to the split — they still import `crate::config` / `crate::notch::state`, so they
   would not build if enabled — and it is a read-only reference; treat `venu-src/` as the behavioural
   reference until a `windows-check` CI job exists.
3. Always pass `--offline`. Never add a dependency without checking it is already in `Cargo.lock` or the user approves network use.
4. Warnings are errors (`-D warnings`). Fix, don't `#[allow]`.
5. Wayland constraints are real: no global pointer/hotkey grabs, no foreign window access. Use layer-shell, portals, D-Bus. Don't hack around them (no X11/XWayland fallbacks, no uinput).
6. Runtime sockets, preview signal & webhook token live in `$XDG_RUNTIME_DIR` (`venu-agent.sock`, `venu-control.sock`, `venu-webhook.token`, `venu-flash-preview`, `0600`), falling back via `runtime_dir.rs` to `$XDG_CACHE_HOME/venu/` → `~/.cache/venu/` → `/tmp/venu-<uid>/` (`0700`). Webhook binds `127.0.0.1:18923` with mandatory Bearer/`X-Venu-Token` auth on TCP `POST`. Don't use bare world-writable `/tmp` file paths.
7. Don't touch the user's `~/.claude/settings.json`, `~/.codex/config.toml` or `~/.config/systemd/user` except through `venu --setup-hooks` / `install.sh`, and always keep it idempotent + reversible with backup.
8. Parity ledger honesty: mark an item `Verified` only with a test, golden PNG or recorded command output. Update `docs/port/parity-ledger.md` with the change.
9. Never commit `target/`, `graphify-out/`, `venu-src/target`. Screenshots in the repo must be notch-region crops only.
10. UI/visual changes: follow the user's global rules (design on Stitch and get approval before editing UI code; no AI-slop copy). Multi-provider AI Usage UI (Stitch Project `14688668702509633029`) and EN/TR localization are approved and implemented (`paint.rs::paint_usage`, `gui/page_usage.rs`, `i18n.rs`).
11. Honour MIT attribution (Nakul Srivastava) in README/LICENSE/packaging.

## Verifying changes

- Logic: `cargo test -p venu-core --offline`.
- Rendering: `cargo test -p venu-platform-linux --offline` (deterministic compare-only checks against golden PNGs in `docs/port/spikes/golden`; pass `UPDATE_GOLDEN=1` only when intentionally regenerating baselines).
- Live behaviour (hover, scroll, multi-monitor, HiDPI, hotkeys) needs a real Plasma session: run `target/release/venu` and check manually. Say so explicitly if you could not.
- Before claiming done: tests + release build + `--smoke-secs 3` output, quoted.

## Known gotchas

- Single-instance `ControlServer` binds before `WebhookServer`, and `--smoke-secs` runs use an isolated `SmokeTempDir` with `port: 0` + temp sockets so smoke checks never collide with a running `venu.service` on port `18923`.
- Global hotkeys: `KGlobalAccel.doRegister` is unavailable on Plasma 6.8 and the `GlobalShortcuts` portal only attaches if shortcuts are already pre-bound in a session. Supported path is KDE Custom Shortcuts (`[services][venu.desktop]`) bound to `venu --toggle` / `venu --click-through`.
- `MouseTrigger`: `CtrlClick`/`AltClick`/`ShiftClick` while the notch is closed are constrained on Wayland because closed surfaces use `KeyboardInteractivity::None` and do not receive `wl_keyboard.modifiers`; `MiddleClick`, `BackButton`, and `ForwardButton` arrive over `wl_pointer`.
- `golden_renders` compares rendered PNGs pixel-for-pixel using `PaintInputs.clock_override` and fixed notification timestamps; test runs do NOT overwrite `docs/port/spikes/golden/*.png` unless `UPDATE_GOLDEN=1` is set.
- Packaging uses `packaging/linux/venu.spec` + `packaging/linux/venu.png` and does not depend on `venu-src/` (`git archive` + `rpmspec -P packaging/linux/venu.spec`).
- Auto-retract: a covering or nearby window (KWin `frameGeometry` report) or a full-screen app folds the
  notch into a tab (`notch/retract.rs`), composited by `Renderer2D::compose_squash`; `poll_fold` runs on every
  dispatch so a resting notch still notices a window arriving. The KWin script must keep filtering Venu's own
  layer surface by `resourceClass` — KWin lists it as a normal window, and without the filter the notch folds
  for itself forever. `input.hover_in_fullscreen` now defaults to on (hover reveals the folded tab); off means
  "silent screen": the surface empties completely.
- Fold damage: the pixmap is cleared every frame but the compositor keeps whatever is not damaged, so
  the damage rect must include the **un-squashed** frame plus the **last resting** frame
  (`resting_reach`) — satellite pods leave `build_scene` the moment a fold starts, so their rects only
  exist in the resting frame. A fold transition also forces one full repaint. Fully folded frames paint
  only the tab (`paint::FOLD_FRAME_INVISIBLE`). Notification expiry runs off `state.tick`, so the loop
  must keep drawing while a toast is up (`NotchState::toast_up`) or the toast freezes forever.
- Local `graphify` extraction outputs live in `graphify-out/` (gitignored).
