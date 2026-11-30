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
  ~/.local/share/icons/hicolor/{512x512,256x256,128x128,64x64,48x48,32x32}/apps/venu.png
  ~/.local/share/applications/venu.desktop
  ~/.local/share/metainfo/venu.metainfo.xml
  ~/.local/share/licenses/venu/LICENSE
  ~/.local/share/venu/hooks/*.sh
  ~/.config/systemd/user/venu.service

$XDG_DATA_HOME / $XDG_CONFIG_HOME are honoured when set.
venu.png is a 512x512 source bitmap and is installed unchanged at that size.
Smaller sizes are produced by downscaling it with ImageMagick (`magick` or
`convert`); when neither is installed they are skipped, the compositor scales
the 512x512 icon down, and the install still succeeds.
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

BIN_SRC="${REPO_ROOT}/target/release/venu"
ICON_SRC="${SCRIPT_DIR}/venu.png"
DESKTOP_SRC="${SCRIPT_DIR}/venu.desktop"
SERVICE_SRC="${SCRIPT_DIR}/venu.service"
METAINFO_SRC="${SCRIPT_DIR}/venu.metainfo.xml"
LICENSE_SRC="${REPO_ROOT}/LICENSE"
HOOKS_DIR_SRC="${REPO_ROOT}/scripts/notch-hooks"

ICON_ROOT="${DATA_HOME}/icons/hicolor"
# venu.png ships as a 512x512 bitmap; the sizes below are generated from it.
ICON_SOURCE_SIZE=512
ICON_SIZES="512 256 128 64 48 32"

BIN_DST="${HOME}/.local/bin/venu"
ICON_DST="${ICON_ROOT}/${ICON_SOURCE_SIZE}x${ICON_SOURCE_SIZE}/apps/venu.png"
DESKTOP_DST="${DATA_HOME}/applications/venu.desktop"
METAINFO_DST="${DATA_HOME}/metainfo/venu.metainfo.xml"
LICENSE_DST="${DATA_HOME}/licenses/venu/LICENSE"
HOOKS_DIR_DST="${DATA_HOME}/venu/hooks"
SERVICE_DST="${CONFIG_HOME}/systemd/user/venu.service"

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
    "$(dirname "$METAINFO_DST")" \
    "$(dirname "$LICENSE_DST")" \
    "$HOOKS_DIR_DST" \
    "$(dirname "$SERVICE_DST")"

run install -m 0755 "$BIN_SRC" "$BIN_DST"
run install -m 0644 "$DESKTOP_SRC" "$DESKTOP_DST"
run install -m 0644 "$SERVICE_SRC" "$SERVICE_DST"

# Reload the user manager so a changed unit file takes effect even when the
# service is not (re)enabled in this run. Missing systemd is a note, not a
# failure: the files are installed either way.
if command -v systemctl >/dev/null 2>&1 && [[ -n "${XDG_RUNTIME_DIR:-}" ]]; then
    run systemctl --user daemon-reload || echo "Note: 'systemctl --user daemon-reload' failed; the unit was still installed." >&2
else
    echo "Note: systemd user manager unavailable here; skipping daemon-reload." >&2
fi

# MIT attribution obligation: the licence text ships with the user install.
run install -m 0644 "$LICENSE_SRC" "$LICENSE_DST"

# AppStream metadata so Discover / GNOME Software can list the app.
if [[ -f "$METAINFO_SRC" ]]; then
    run install -m 0644 "$METAINFO_SRC" "$METAINFO_DST"
else
    echo "Warning: $METAINFO_SRC missing; skipping AppStream metadata." >&2
fi

if [[ -f "$ICON_SRC" ]]; then
    ICON_TOOL=""
    if command -v magick >/dev/null 2>&1; then
        ICON_TOOL="magick"
    elif command -v convert >/dev/null 2>&1; then
        ICON_TOOL="convert"
    fi

    for size in $ICON_SIZES; do
        icon_out="${ICON_ROOT}/${size}x${size}/apps/venu.png"
        run mkdir -p "$(dirname "$icon_out")"
        if [[ "$size" -eq "$ICON_SOURCE_SIZE" ]]; then
            # The source bitmap is already this size: install it byte-for-byte
            # rather than re-encoding it through ImageMagick.
            run install -m 0644 "$ICON_SRC" "$icon_out"
        elif [[ -n "$ICON_TOOL" ]]; then
            # -resize keeps the aspect ratio; venu.png is square so this is exact.
            run "$ICON_TOOL" "$ICON_SRC" -resize "${size}x${size}" "$icon_out"
        fi
    done
    if [[ -z "$ICON_TOOL" ]]; then
        echo "Note: neither 'magick' nor 'convert' found; only the ${ICON_SOURCE_SIZE}x${ICON_SOURCE_SIZE} icon was installed." >&2
    fi
else
    echo "Warning: $ICON_SRC missing; skipping icons." >&2
fi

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

refresh_caches() {
    if command -v update-desktop-database >/dev/null 2>&1; then
        run update-desktop-database "${DATA_HOME}/applications" >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1 && [[ -f "${ICON_ROOT}/index.theme" ]]; then
        run gtk-update-icon-cache -q -t "${ICON_ROOT}" >/dev/null 2>&1 || true
    fi
    if command -v kbuildsycoca6 >/dev/null 2>&1; then
        run kbuildsycoca6 --noincremental >/dev/null 2>&1 || true
    fi
}

refresh_caches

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
echo "License (MIT): ${LICENSE_DST}"
