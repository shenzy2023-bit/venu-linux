# Task: Phase 1c – Fix `venu-core` compile error, run tests & clippy, write report

Working directory: `/home/efe/project/deneme`
Dependencies are now cached locally in `~/.cargo`. Use `export CARGO_HTTP_CAINFO="$SSL_CERT_FILE"` (or `--offline` if network is restricted).

## Steps
1. Fix the type mismatch in `crates/venu-core/src/notch/shelf.rs:213` (`Box<dyn FolderWatcher>` instead of `Box<NoopWatcher>`).
2. Run and fix any remaining compile errors or warnings across the workspace:
   - `cargo test -p venu-core`
   - `cargo test -p venu` (including `startup_smoke`)
   - `cargo check --workspace`
   - `cargo clippy -p venu-core -p venu-platform-linux -p venu -- -D warnings`
3. Write `docs/port/phase1-report.md` summarizing:
   - Crate layout (`venu-core`, `venu-platform-win`, `venu-platform-linux`, `venu`)
   - `Platform` trait summary
   - Exact test counts and clippy output observed.
4. Do NOT touch `venu-src/` or `spikes/`. Keep `venu-core` math and logic 100% faithful to `venu-src`.
