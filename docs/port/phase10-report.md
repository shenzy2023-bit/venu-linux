# Phase 10 Report: AI CLI Hooks Wiring & End-to-End Verification

## Summary of Changes

1. **`crates/venu-platform-linux/src/hooks_setup.rs`** (exported from `crates/venu-platform-linux/src/lib.rs`):
   - Implemented `SetupHooksOptions`, `SetupHooksReport`, and `run_setup_hooks(opts: &SetupHooksOptions) -> Result<SetupHooksReport, String>`.
   - Resolves `hooks_dir` in order: `opts.hooks_dir_override`, `$HOME/.local/share/venu/hooks` (when all expected scripts exist), `<manifest_dir>/../../scripts/notch-hooks`, or `scripts/notch-hooks` under current working directory.
   - Wires hooks idempotently with `.venu-bak` backups before modification and full preservation of unrelated keys/hooks:
     - Claude Code (`~/.claude/settings.json`): `hooks.UserPromptSubmit`, `hooks.Notification`, `hooks.Stop`, and `statusLine` (warns without overwriting custom non-Venu `statusLine`).
     - Codex CLI (`~/.codex/config.toml`): top-level `notify = ["<hooks_dir>/codex-notify.sh"]` inserted before any `[section]` header (warns without overwriting custom non-Venu `notify`).
     - Antigravity (`~/.gemini/config/hooks.json`): `hooks.Stop` with `<hooks_dir>/antigravity-notify.sh`.
   - Supports `--dry-run` (zero filesystem writes) and `--remove` (cleanly removes only Venu hooks).
   - Added 5 unit tests covering fresh setup, idempotency, preservation/warnings, `--dry-run`, and `--remove`.

2. **CLI & Installer Integration**:
   - `crates/venu/src/main.rs`: added `--setup-hooks`, `--dry-run`, and `--remove` CLI flags.
   - `packaging/linux/install.sh`: added optional `--wire-hooks` flag (invoking `venu --setup-hooks` or `venu --setup-hooks --dry-run` in dry-run mode) and a hint when omitted.

3. **Documentation (`README-LINUX.md`)**:
   - Updated the Unix socket path from `/tmp/venu-agent.sock` to `$XDG_RUNTIME_DIR/venu-agent.sock` (matching `webhook.rs`).
   - Documented `venu --setup-hooks [--dry-run|--remove]`.

---

## Verification Outputs (Exact Observed Results)

### 1. Workspace Test Suite (`--offline`, `-D warnings`)

Command:
```bash
RUSTFLAGS="-D warnings" cargo test --workspace --offline
```

Result: `exit 0` (156 tests passed, 0 failed, 0 ignored):
- `venu` unit + `startup_smoke`: `0 passed; 0 failed`
- `venu_core`: `102 passed; 0 failed; 0 ignored`
- `venu_platform_linux`: `41 passed; 0 failed; 0 ignored` (including all 5 `hooks_setup::tests::*` tests)
- `golden_renders`: `7 passed; 0 failed; 0 ignored`
- `renderer_smoke`: `6 passed; 0 failed; 0 ignored`
- `venu_platform_win`: `0 passed; 0 failed`

### 2. Release Build (`--offline`, `-D warnings`)

Command:
```bash
RUSTFLAGS="-D warnings" cargo build --release --offline -p venu
```

Output:
```text
   Compiling venu-platform-linux v0.6.1 (/home/efe/project/deneme/crates/venu-platform-linux)
   Compiling venu v0.6.1 (/home/efe/project/deneme/crates/venu)
    Finished `release` profile [optimized] target(s) in 13.59s
```

### 3. CLI `--setup-hooks` Dry-Run, Live Setup, and Idempotency

Dry-run:
```text
$ ./target/release/venu --setup-hooks --dry-run
Venu hook dry-run setup (hooks_dir: /home/efe/project/deneme/scripts/notch-hooks)
  - would update /home/efe/.claude/settings.json
  - would update /home/efe/.codex/config.toml
  - would create /home/efe/.gemini/config/hooks.json
  backup: /home/efe/.claude/settings.json.venu-bak
  backup: /home/efe/.codex/config.toml.venu-bak
```

Live setup:
```text
$ ./target/release/venu --setup-hooks
Venu hook setup (hooks_dir: /home/efe/project/deneme/scripts/notch-hooks)
  - updated /home/efe/.claude/settings.json
  - updated /home/efe/.codex/config.toml
  - created /home/efe/.gemini/config/hooks.json
  backup: /home/efe/.claude/settings.json.venu-bak
  backup: /home/efe/.codex/config.toml.venu-bak
```

Second run (idempotency check):
```text
$ ./target/release/venu --setup-hooks
Venu hook setup (hooks_dir: /home/efe/project/deneme/scripts/notch-hooks)
  No changes needed.
```

Backup and config files verified on disk:
```text
-rw-r--r--. 1 efe efe 809 Kas 13 09:06 /home/efe/.claude/settings.json
-rw-r--r--. 1 efe efe  22 Kas 13 09:06 /home/efe/.claude/settings.json.venu-bak
-rw-------. 1 efe efe 171 Kas 13 09:06 /home/efe/.codex/config.toml
-rw-------. 1 efe efe  97 Kas 13 09:06 /home/efe/.codex/config.toml.venu-bak
-rw-r--r--. 1 efe efe 233 Kas 13 09:06 /home/efe/.gemini/config/hooks.json
```

### 4. End-to-End Live Webhook Check (`--smoke-secs 8`)

Running `./target/release/venu --smoke-secs 8` in background (with `HTTP_PROXY`/`http_proxy` unset so `curl` connects directly to `127.0.0.1:18923`):

```text
--- GET / ---
{"status":"running","service":"Venu Dynamic Notch"}
HTTP 200
--- claude-activity.sh ---
exit=0
--- claude-notify.sh ---
exit=0
--- claude-usage.sh ---
ctx 42.5%  |  $1.23  |  5h 15.0%
exit=0
--- codex-notify.sh ---
exit=0
--- antigravity-notify.sh ---
{}
exit=0
--- venu smoke exit=0 ---
venu 0.6.1 (platform: linux-wayland)
[venu-hotkeys] failed to register shortcut 0: global hotkeys unavailable (KGlobalAccel.doRegister unavailable: org.freedesktop.DBus.Error.UnknownMethod: No such method 'doRegister' in interface 'org.kde.KGlobalAccel' at object path '/kglobalaccel' (signature '(ssss)'); org.freedesktop.portal.GlobalShortcuts (v2) requires an interactive portal session; configure shortcuts in your desktop environment or run under KDE KGlobalAccel)
[venu-hotkeys] failed to register shortcut 1: global hotkeys unavailable (KGlobalAccel.doRegister unavailable: org.freedesktop.DBus.Error.UnknownMethod: No such method 'doRegister' in interface 'org.kde.KGlobalAccel' at object path '/kglobalaccel' (signature '(ssss)'); org.freedesktop.portal.GlobalShortcuts (v2) requires an interactive portal session; configure shortcuts in your desktop environment or run under KDE KGlobalAccel)
venu exited cleanly: frames=2 elapsed=8.03s avg_fps=0.2
```
