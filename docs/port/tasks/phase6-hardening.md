# Task: Phase 6a – Security Hardening, Release Build & Performance Measurement

Working directory: `/home/efe/project/deneme`
Target files to audit & harden:
- `crates/venu-platform-linux/src/webhook.rs` (HTTP listener on `127.0.0.1` + Unix socket `/tmp/venu-agent.sock`)
- `crates/venu-platform-linux/src/notifications.rs`
- `crates/venu-platform-linux/src/clipboard.rs`
- `crates/venu-platform-linux/src/autostart.rs`
- `crates/venu-platform-linux/src/hotkeys.rs`
- `crates/venu-core/src/notch/shelf.rs`

## Environment rules
- Always use `--offline` for `cargo` commands.
- Keep `RUSTFLAGS="-D warnings"` clean (0 warnings).
- Do NOT leave background processes running.

## Steps
1. **Security hardening (`defense-in-depth`):**
   - Inspect `webhook.rs`:
     - Ensure Unix socket `/tmp/venu-agent.sock` (or `$XDG_RUNTIME_DIR/venu-agent.sock`) sets strict permissions `0o600` (`std::os::unix::fs::PermissionsExt`) immediately on bind, and prefer `$XDG_RUNTIME_DIR/venu-agent.sock` if set (with `/tmp/venu-agent.sock` fallback or symlink/config) so other local users on a multi-user system cannot inject fake notifications!
     - Ensure HTTP request body size is capped (e.g. <= 64 KiB) and socket read timeouts are set so a slow client cannot stall the webhook thread.
     - Add unit tests verifying oversized payload rejection and socket permissions.
   - Inspect `clipboard.rs`: ensure private/empty/oversized (> 1 MiB) clipboard entries are safely skipped or bounded so memory cannot grow unboundedly.
   - Inspect `autostart.rs` and `shelf.rs`: verify proper shell/desktop-entry quoting and no command injection when opening paths (`xdg-open` passes path as a discrete `Command::arg`, never via `sh -c`).
2. **Release build & Performance measurement:**
   - Build release binary: `RUSTFLAGS="-D warnings" cargo build --release --offline -p venu`
   - Run `./target/release/venu --smoke-secs 15` and sample `/proc/<pid>/stat` + `VmRSS` from `/proc/<pid>/status` over the 15s run (both idle/resting and startup) to measure real release CPU%, RSS (MiB), and frame pacing.
   - Verify all tests pass: `cargo test --workspace --offline`.
3. Write `docs/port/phase6-hardening-report.md` with:
   - Security findings fixed and verified
   - Exact release binary size, CPU%, RSS, and FPS measurements
   - Any remaining runtime items (e.g. interactive global shortcuts portal approval).
