#!/usr/bin/env bash
set -euo pipefail

DRY_RUN=0
PURGE_CONFIG=0

for arg in "$@"; do
    case "$arg" in
        --dry-run)
            DRY_RUN=1
            ;;
        --purge-config)
            PURGE_CONFIG=1
            ;;
        -h|--help)
            cat <<'EOF'
Usage: uninstall.sh [--dry-run] [--purge-config]

Removes Venu files installed in user-space directories under $HOME.

Always removes the XDG autostart entry, the AppStream metadata, the
installed LICENSE, every installed icon size, and unwires the AI CLI
hooks via `venu --setup-hooks --remove` (before the binary is deleted).

  --purge-config  also delete ~/.config/venu (saved settings and session state)
EOF
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

DATA_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}"
CONFIG_HOME="${XDG_CONFIG_HOME:-${HOME}/.config}"

BIN_DST="${HOME}/.local/bin/venu"
ICON_ROOT="${DATA_HOME}/icons/hicolor"
# Must match ICON_SIZES in install.sh (512x512 is the source bitmap size).
ICON_SIZES="512 256 128 64 48 32"
AUTOSTART_DST="${CONFIG_HOME}/autostart/venu.desktop"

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

# Unwire hooks while the binary still exists (it edits ~/.claude and ~/.codex
# configs with backups). Best-effort: never fail the uninstall on it.
HOOK_BIN=""
if [[ -x "$BIN_DST" ]]; then
    HOOK_BIN="$BIN_DST"
elif command -v venu >/dev/null 2>&1; then
    HOOK_BIN="$(command -v venu)"
fi
if [[ -n "$HOOK_BIN" ]]; then
    run "$HOOK_BIN" --setup-hooks --remove || true
else
    echo "No installed venu binary found; skipping '--setup-hooks --remove'." >&2
fi

run rm -f \
    "$BIN_DST" \
    "${DATA_HOME}/applications/venu.desktop" \
    "${DATA_HOME}/metainfo/venu.metainfo.xml" \
    "${DATA_HOME}/licenses/venu/LICENSE" \
    "$AUTOSTART_DST" \
    "${CONFIG_HOME}/systemd/user/venu.service"

# Every icon size install.sh may have written (individual files, not the tree).
# rm -f keeps this idempotent, so a dry run shows the full set unconditionally.
for size in $ICON_SIZES; do
    run rm -f "${ICON_ROOT}/${size}x${size}/apps/venu.png"
done

if [[ -d "${DATA_HOME}/venu/hooks" ]]; then
    run rm -rf "${DATA_HOME}/venu/hooks"
fi
if [[ -d "${DATA_HOME}/venu" ]]; then
    run rmdir "${DATA_HOME}/venu" 2>/dev/null || true
fi
if [[ -d "${DATA_HOME}/licenses/venu" ]]; then
    run rmdir "${DATA_HOME}/licenses/venu" 2>/dev/null || true
fi

if [[ "$PURGE_CONFIG" -eq 1 ]]; then
    if [[ -d "${CONFIG_HOME}/venu" ]]; then
        # Only the app's own config directory (config.json + recovery copies).
        run rm -rf "${CONFIG_HOME}/venu"
    fi
fi

if command -v systemctl >/dev/null 2>&1 && [[ -n "${XDG_RUNTIME_DIR:-}" ]]; then
    run systemctl --user daemon-reload || true
fi

if command -v update-desktop-database >/dev/null 2>&1; then
    run update-desktop-database "${DATA_HOME}/applications" >/dev/null 2>&1 || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1 && [[ -f "${ICON_ROOT}/index.theme" ]]; then
    run gtk-update-icon-cache -q -t "${ICON_ROOT}" >/dev/null 2>&1 || true
fi
if command -v kbuildsycoca6 >/dev/null 2>&1; then
    run kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
fi

echo "Venu user-space uninstallation complete."
if [[ "$PURGE_CONFIG" -eq 1 ]]; then
    echo "Purged configuration: ${CONFIG_HOME}/venu"
else
    echo "Kept configuration: ${CONFIG_HOME}/venu (use --purge-config to delete it)."
fi
