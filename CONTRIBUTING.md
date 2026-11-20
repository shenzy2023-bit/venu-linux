# Contributing

Contributions for the Linux (KDE Plasma 6 Wayland) port are welcome.

## Development Rules

1. **Core vs. platform separation:** Put platform-independent state, math, parsing, and rendering logic in `crates/venu-core` with unit tests. Keep OS/Wayland/D-Bus/file I/O glue in `crates/venu-platform-linux`.
2. **Wayland boundaries:** Do not introduce X11/XWayland workarounds, `uinput` injection, or global pointer grabs. Use `wlr-layer-shell`, portals, and D-Bus.
3. **Compiler & lint standards:** Code must build and pass tests cleanly with zero warnings (`RUSTFLAGS="-D warnings"`), pass `cargo fmt --all -- --check`, and pass `cargo clippy --workspace --all-targets -- -D warnings`. Do not silence warnings with `#[allow(...)]`.
4. **Windows crate:** Do not modify `crates/venu-platform-win` for Linux changes, and avoid breaking shared `venu-core` interfaces without verifying compatibility.
5. **Screenshots:** Any screenshots added to the repository must be tight notch-region crops only—never full-desktop captures.

## Running Checks Locally

```bash
RUSTFLAGS="-D warnings" cargo test --workspace --offline
RUSTFLAGS="-D warnings" cargo build --release --offline -p venu
target/release/venu --smoke-secs 3
```

If golden renders legitimately change, inspect the rendered PNGs visually and regenerate explicitly with:

```bash
UPDATE_GOLDEN=1 RUSTFLAGS="-D warnings" cargo test -p venu-platform-linux --test golden_renders --offline
```

## Pull Requests

- Keep changes focused and include unit or integration tests for new logic.
- Update `docs/port/parity-ledger.md` when behavior or verification status changes, marking items `Verified` only with recorded test/command evidence.
