# Security Policy

## Supported Scope

This fork maintains `crates/venu-core`, `crates/venu-platform-linux`, `crates/venu`, `scripts/notch-hooks/`, and `packaging/linux/` targeting Fedora 44 and KDE Plasma 6 Wayland.

`crates/venu-platform-win` is kept as an upstream Windows reference and is not maintained here.

## Local Trust Boundaries

- **Control & Agent Unix sockets (`venu-control.sock`, `venu-agent.sock`):** Bound in `$XDG_RUNTIME_DIR` (falling back to `$XDG_CACHE_HOME/venu/`, `~/.cache/venu/`, or `/tmp/venu-<uid>/` inside a user-owned `0700` non-symlink directory) with `0600` socket permissions.
- **Local HTTP webhook (`127.0.0.1:18923`):** Bound to loopback only. `POST` requests require a 64-hex-char bearer token (`0600` token file `venu-webhook.token`) via `Authorization: Bearer <token>` or `X-Venu-Token: <token>`. Requests are capped at 64 KiB with a 5-second read deadline.
- **External openers & providers:** `xdg-open` targets are validated to permit only `http://`, `https://`, or existing canonical local paths. Usage polling never logs or stores account email addresses.

## Reporting a Vulnerability

Please report security issues privately through GitHub Security Advisories on this repository instead of opening a public issue. Include:

1. Affected component (`webhook`, `ipc`, `hooks_setup`, `clipboard`, `calendar_bridge`, etc.).
2. Reproduction steps or proof of concept.
3. Expected vs. observed behavior and environment details (distro, Plasma/KWin version).
