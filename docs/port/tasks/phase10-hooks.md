# Phase 10 Task: AI CLI Hooks Wiring & End-to-End Verification (P10)

## Goal
Implement idempotent, reversible CLI hook wiring for Claude Code, Codex CLI, and Antigravity, fix the README socket path inconsistency, and verify all hook scripts end-to-end against Venu's webhook server.

## Requirements

1. **New module `crates/venu-platform-linux/src/hooks_setup.rs` (exported from `lib.rs`):**
   - Implement `SetupHooksOptions { dry_run: bool, remove: bool, home_override: Option<PathBuf>, hooks_dir_override: Option<PathBuf> }` and `run_setup_hooks(opts: &SetupHooksOptions) -> Result<SetupHooksReport, String>`.
   - Resolve `hooks_dir`:
     1. `opts.hooks_dir_override` if set
     2. `$HOME/.local/share/venu/hooks` if all expected scripts exist there
     3. Fallback to `<manifest_dir>/../../scripts/notch-hooks` (or current dir `scripts/notch-hooks`) if running from repo.
   - **Claude Code (`<HOME>/.claude/settings.json`):**
     - Parse existing JSON (or `{}` if missing), preserve all existing keys and existing non-Venu hooks.
     - Backup existing file before modifying (only once per run if changed, e.g. `settings.json.venu-bak`).
     - Register idempotently:
       - `hooks.UserPromptSubmit`: `[{"hooks": [{"type": "command", "command": "<hooks_dir>/claude-activity.sh"}]}]`
       - `hooks.Notification`: `[{"hooks": [{"type": "command", "command": "<hooks_dir>/claude-notify.sh"}]}]`
       - `hooks.Stop`: `[{"hooks": [{"type": "command", "command": "<hooks_dir>/claude-notify.sh"}]}]`
       - `statusLine`: `{"type": "command", "command": "<hooks_dir>/claude-usage.sh"}` (if `statusLine` already exists and is not a Venu script, leave it untouched and record a warning in report).
     - On `--remove`: remove Venu entries cleanly without touching other hooks/settings.
   - **Codex CLI (`<HOME>/.codex/config.toml`):**
     - Backup if exists, preserve existing TOML settings.
     - Set top-level `notify = ["<hooks_dir>/codex-notify.sh"]` idempotently (if another non-Venu `notify` exists, warn and do not overwrite).
     - On `--remove`: remove Venu `notify` line cleanly.
   - **Antigravity (`<HOME>/.gemini/config/hooks.json`):**
     - Inspect if `~/.gemini/config/hooks.json` exists or create standard hook structure preserving existing keys.
     - Register `<hooks_dir>/antigravity-notify.sh` under `Stop` hook idempotently, and support `--remove`.
   - `--dry-run`: perform zero filesystem writes and print/return planned actions.
   - **Unit tests** in `hooks_setup.rs` using `tempfile::TempDir` (or `std::env::temp_dir()`):
     - Fresh setup creates valid JSON/TOML entries.
     - Running twice is idempotent (no duplicate hook entries).
     - Preserves existing unrelated keys/hooks and warns without clobbering custom `statusLine`/`notify`.
     - `--dry-run` writes nothing.
     - `--remove` removes only Venu hooks cleanly.

2. **CLI & Installer Integration:**
   - In `crates/venu/src/main.rs`: support `venu --setup-hooks [--dry-run] [--remove]`.
   - In `packaging/linux/install.sh`: add optional `--wire-hooks` flag that invokes the built `venu --setup-hooks` (or prints hint).

3. **Documentation Fix (`README-LINUX.md`):**
   - Fix line 69 `/tmp/venu-agent.sock` -> `$XDG_RUNTIME_DIR/venu-agent.sock` (matching `webhook.rs`).
   - Document `venu --setup-hooks [--dry-run|--remove]`.

4. **Verification (MUST use `--offline` for cargo):**
   - Run `RUSTFLAGS="-D warnings" cargo test --workspace --offline`.
   - Run `RUSTFLAGS="-D warnings" cargo build --release --offline -p venu`.
   - Test `./target/release/venu --setup-hooks --dry-run`, then run `./target/release/venu --setup-hooks` on the real home directory (making sure existing files are backed up cleanly).
   - End-to-end live webhook check: start `./target/release/venu --smoke-secs 8` in background, wait 1s, pipe sample JSON into `claude-activity.sh`, `claude-notify.sh`, `claude-usage.sh`, `codex-notify.sh`, `antigravity-notify.sh`, verify exit 0 and no errors, then wait for smoke exit.
   - Write `docs/port/phase10-report.md` with exact observed outputs.
