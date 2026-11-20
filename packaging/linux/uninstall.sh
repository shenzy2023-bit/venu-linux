#!/usr/bin/env bash
set -euo pipefail

DRY_RUN=0

for arg in "$@"; do
    case "$arg" in
        --dry-run)
            DRY_RUN=1
            ;;
        -h|--help)
            cat <<'EOF'
Usage: uninstall.sh [--dry-run]

Removes Venu files installed in user-space directories under $HOME.
EOF
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

run() {
    if [[ "$DRY_RUN" -eq 1 ]]; then
        echo "[dry-run] $*"
    else
        "$@"
    fi
}

if command -v systemctl >/dev/null 2>&1 && [[ -n "${XDG_RUNTIME_DIR:-}" ]]; then
    if systemctl --user is-active --quiet venu.service 2>/dev/null || systemctl --user is-enabled --quiet venu.service 2>/dev/null; then
        run systemctl --user disable --now venu.service || true
    fi
fi

run rm -f \
    "${HOME}/.local/bin/venu" \
    "${HOME}/.local/share/icons/hicolor/256x256/apps/venu.png" \
    "${HOME}/.local/share/applications/venu.desktop" \
    "${HOME}/.config/systemd/user/venu.service"

if [[ -d "${HOME}/.local/share/venu/hooks" ]]; then
    run rm -rf "${HOME}/.local/share/venu/hooks"
fi
if [[ -d "${HOME}/.local/share/venu" ]]; then
    run rmdir "${HOME}/.local/share/venu" 2>/dev/null || true
fi

if command -v systemctl >/dev/null 2>&1 && [[ -n "${XDG_RUNTIME_DIR:-}" ]]; then
    run systemctl --user daemon-reload || true
fi

echo "Venu user-space uninstallation complete."
