# AGENTS.md — Venu (Linux / KDE Plasma 6 Wayland port)

Venu is a "Dynamic Notch" overlay. Upstream is the Windows app
(`imnakul/venu---Dynamic-Notch-for-Windows`, MIT). This repo is a Rust port
targeting **Fedora 44 + KDE Plasma 6 Wayland**. The upstream Windows source is
kept as a read-only reference in `venu-src/` (nested git clone, tag v0.6.1).

## Layout

| Path | Role |
|---|---|
| `crates/venu-core` | Platform-independent logic: config (`config.rs`), notch state/layout/geometry/paint (`notch/*`), calendar, timers, flash/edge math. No OS APIs. |
| `crates/venu-platform-linux` | Linux backend: layer-shell window (`window.rs`), tiny-skia/cosmic-text renderer, egui Settings (`gui/`), D-Bus media/notifications/power/tray, webhook + IPC sockets, hotkeys, flash, edge overlay, hook wiring. |
| `crates/venu-platform-win` | Windows backend (Win32/D2D/WinRT). Compiles only on Windows; reference for parity. Do not edit for Linux work. |
| `crates/venu` | Binary. Selects the backend by `cfg(target_os)`, parses CLI flags. |
| `packaging/linux` | `install.sh`, `uninstall.sh`, `.desktop`, systemd user unit, RPM spec. |
| `scripts/notch-hooks` | POSIX bash hooks for Claude Code / Codex / Antigravity → webhook. |
| `docs/port` | ADRs, per-phase task briefs/reports, `parity-ledger.md`, golden PNGs. |
| `spikes/layer-notch` | Early layer-shell prototype. Not part of the workspace. |
| `venu-src/` | Upstream Windows code. Read-only. |

## Build / test / run

```bash
sudo dnf install rust cargo gcc pkgconf-pkg-config wayland-devel libxkbcommon-devel dbus-devel openssl-devel
RUSTFLAGS="-D warnings" cargo test  --workspace --offline
RUSTFLAGS="-D warnings" cargo build --release --offline -p venu
target/release/venu --smoke-secs 5     # headless-ish smoke run, exits by itself
./packaging/linux/install.sh --dry-run # then without flag; --enable-service for systemd
```

Expected baseline: all tests pass (core 125, linux 66, golden 9, renderer 7, e2e 4).
`cargo clippy` is not installed here; `sudo dnf install clippy rustfmt` if needed.

CLI: `venu`, `--settings`, `--toggle`, `--click-through`, `--output <name>`,
`--smoke-secs N`, `--setup-hooks [--dry-run|--remove]`.

## Rules for agents

1. Put logic in `venu-core` when it has no OS dependency, and unit-test it there. Platform crates should only do I/O, rendering and protocol glue.
2. Keep Linux and Windows backends behaviourally in sync. When changing core config/state, check `venu-platform-win` still compiles in principle (it is cfg-gated, so `cargo check` on Linux will not prove it).
3. Always pass `--offline`. Never add a dependency without checking it is already in `Cargo.lock` or the user approves network use.
4. Warnings are errors (`-D warnings`). Fix, don't `#[allow]`.
5. Wayland constraints are real: no global pointer/hotkey grabs, no foreign window access. Use layer-shell, portals, D-Bus. Don't hack around them (no X11/XWayland fallbacks, no uinput).
6. Runtime sockets & webhook token live in `$XDG_RUNTIME_DIR` (`venu-agent.sock`, `venu-control.sock`, `venu-webhook.token`, `0600`), falling back to `$XDG_CACHE_HOME/venu/` → `~/.cache/venu/` → `/tmp/venu-<uid>/` (`0700`). Webhook binds `127.0.0.1:18923` with mandatory Bearer/`X-Venu-Token` auth on TCP `POST`. Don't use bare world-writable `/tmp` file paths.
7. Don't touch the user's `~/.claude/settings.json`, `~/.codex/config.toml` or `~/.config/systemd/user` except through `venu --setup-hooks` / `install.sh`, and always keep it idempotent + reversible with backup.
8. Parity ledger honesty: mark an item `Verified` only with a test, golden PNG or recorded command output. Update `docs/port/parity-ledger.md` with the change.
9. Never commit `target/`, `spikes/*/target`, `venu-src/target`. Screenshots in the repo must be notch-region crops only.
10. UI/visual changes: follow the user's global rules (design on Stitch and get approval before editing UI code; no AI-slop copy).
11. Honour MIT attribution (Nakul Srivastava) in README/LICENSE/packaging.

## Verifying changes

- Logic: `cargo test -p venu-core --offline`.
- Rendering: `cargo test -p venu-platform-linux --offline` (golden PNGs in `docs/port/spikes/golden`; regenerate only deliberately).
- Live behaviour (hover, scroll, multi-monitor, HiDPI, hotkeys) needs a real Plasma session: run `target/release/venu` and check manually. Say so explicitly if you could not.
- Before claiming done: tests + release build + `--smoke-secs 3` output, quoted.

## Known gotchas

- Single-instance `ControlServer` binds before `WebhookServer`, and `--smoke-secs` runs use an isolated `SmokeTempDir` with `port: 0` + temp sockets so smoke checks never collide with a running `venu.service` on port `18923`.
- Global hotkeys: `KGlobalAccel.doRegister` is unavailable on Plasma 6.8 and the `GlobalShortcuts` portal only attaches if shortcuts are already pre-bound in a session. Supported path is KDE Custom Shortcuts (`[services][venu.desktop]`) bound to `venu --toggle` / `venu --click-through`.
- `MouseTrigger`: `CtrlClick`/`AltClick`/`ShiftClick` while the notch is closed are constrained on Wayland because closed surfaces use `KeyboardInteractivity::None` and do not receive `wl_keyboard.modifiers`; `MiddleClick`, `BackButton`, and `ForwardButton` arrive over `wl_pointer`.
- `golden_renders` integration tests rewrite `docs/port/spikes/golden/*.png` with current local clock timestamps when executed; run `git checkout -- docs/port/spikes/golden/` unless deliberately regenerating goldens.
- Packaging uses `packaging/linux/venu.png` and does not depend on `venu-src/` (`git archive` + `rpmbuild -bb packaging/linux/venu.spec` verified offline with populated `~/.cargo`).
