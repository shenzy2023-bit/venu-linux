#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"

DRY_RUN=0
ENABLE_SERVICE=0
WIRE_HOOKS=0

for arg in "$@"; do
    case "$arg" in
        --dry-run)
            DRY_RUN=1
            ;;
        --enable-service)
            ENABLE_SERVICE=1
            ;;
        --wire-hooks)
            WIRE_HOOKS=1
            ;;
        -h|--help)
            cat <<'EOF'
Usage: install.sh [--dry-run] [--enable-service] [--wire-hooks]

Installs Venu into user-space directories under $HOME:
  ~/.local/bin/venu
  ~/.local/share/icons/hicolor/256x256/apps/venu.png
  ~/.local/share/applications/venu.desktop
  ~/.local/share/venu/hooks/*.sh
  ~/.config/systemd/user/venu.service
EOF
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

BIN_SRC="${REPO_ROOT}/target/release/venu"
ICON_SRC="${SCRIPT_DIR}/venu.png"
DESKTOP_SRC="${SCRIPT_DIR}/venu.desktop"
SERVICE_SRC="${SCRIPT_DIR}/venu.service"
HOOKS_DIR_SRC="${REPO_ROOT}/scripts/notch-hooks"

BIN_DST="${HOME}/.local/bin/venu"
ICON_DST="${HOME}/.local/share/icons/hicolor/256x256/apps/venu.png"
DESKTOP_DST="${HOME}/.local/share/applications/venu.desktop"
HOOKS_DIR_DST="${HOME}/.local/share/venu/hooks"
SERVICE_DST="${HOME}/.config/systemd/user/venu.service"

run() {
    if [[ "$DRY_RUN" -eq 1 ]]; then
        echo "[dry-run] $*"
    else
        "$@"
    fi
}

if [[ ! -x "$BIN_SRC" ]]; then
    if [[ "$DRY_RUN" -eq 1 ]]; then
        echo "[dry-run] Note: release binary not yet built at $BIN_SRC"
        echo "[dry-run]       build it with: RUSTFLAGS=\"-D warnings\" cargo build --release --offline -p venu"
    else
        echo "Release binary not found or not executable at: $BIN_SRC" >&2
        echo "Build it first with: RUSTFLAGS=\"-D warnings\" cargo build --release --offline -p venu" >&2
        exit 1
    fi
fi

run mkdir -p \
    "$(dirname "$BIN_DST")" \
    "$(dirname "$ICON_DST")" \
    "$(dirname "$DESKTOP_DST")" \
    "$HOOKS_DIR_DST" \
    "$(dirname "$SERVICE_DST")"

run install -m 0755 "$BIN_SRC" "$BIN_DST"
run install -m 0644 "$ICON_SRC" "$ICON_DST"
run install -m 0644 "$DESKTOP_SRC" "$DESKTOP_DST"
run install -m 0644 "$SERVICE_SRC" "$SERVICE_DST"

shopt -s nullglob
for hook in "${HOOKS_DIR_SRC}"/*.sh; do
    run install -m 0755 "$hook" "${HOOKS_DIR_DST}/$(basename "$hook")"
done
shopt -u nullglob

if [[ "$ENABLE_SERVICE" -eq 1 ]]; then
    if command -v systemctl >/dev/null 2>&1; then
        run systemctl --user daemon-reload
        run systemctl --user enable --now venu.service
    else
        echo "systemctl not found; skipping systemd user service enablement." >&2
    fi
fi

if [[ "$WIRE_HOOKS" -eq 1 ]]; then
    if [[ "$DRY_RUN" -eq 1 ]]; then
        run "$BIN_SRC" --setup-hooks --dry-run
    else
        run "$BIN_DST" --setup-hooks
    fi
else
    echo "Tip: run 'venu --setup-hooks' (or re-run install.sh --wire-hooks) to wire AI CLI hooks."
fi

echo "Venu user-space installation complete (prefix: ${HOME}/.local)."
