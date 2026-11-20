#!/usr/bin/env bash
# Generic CLI notification helper -> Venu notch webhook.
# Usage:
#   cli-notify.sh <title> [body] [level] [app] [duration]
#   echo "Build finished" | cli-notify.sh "Cargo"

HOST="${VENU_WEBHOOK_HOST:-127.0.0.1}"
PORT="${VENU_WEBHOOK_PORT:-18923}"
if [ -n "${XDG_RUNTIME_DIR:-}" ]; then
    RUNTIME_DIR="$XDG_RUNTIME_DIR"
elif [ -n "${XDG_CACHE_HOME:-}" ]; then
    RUNTIME_DIR="${XDG_CACHE_HOME}/venu"
elif [ -n "${HOME:-}" ]; then
    RUNTIME_DIR="${HOME}/.cache/venu"
else
    RUNTIME_DIR="/tmp/venu-$(id -u)"
fi
SOCK_PATH="${VENU_AGENT_SOCKET:-${RUNTIME_DIR}/venu-agent.sock}"
TOKEN_FILE="${VENU_WEBHOOK_TOKEN_FILE:-${RUNTIME_DIR}/venu-webhook.token}"
TOKEN="${VENU_WEBHOOK_TOKEN:-}"
if [ -z "$TOKEN" ] && [ -r "$TOKEN_FILE" ]; then TOKEN="$(tr -d ' \t\r\n' < "$TOKEN_FILE" 2>/dev/null || true)"; fi

TITLE="${1:-Alert}"
BODY="${2:-}"
LEVEL="${3:-info}"
APP="${4:-CLI}"
DURATION="${5:-4.5}"

if [ -z "$BODY" ] && [ ! -t 0 ]; then
    BODY="$(cat 2>/dev/null || true)"
fi

if command -v python3 >/dev/null 2>&1; then
    PAYLOAD="$(python3 -c '
import json, sys
title, body, level, app, dur = sys.argv[1:6]
try:
    duration = float(dur)
except ValueError:
    duration = 4.5
if level not in ("info", "success", "warning", "action"):
    level = "info"
print(json.dumps({
    "app": app,
    "title": title,
    "body": body,
    "level": level,
    "duration": duration,
}, separators=(",", ":")))
' "$TITLE" "$BODY" "$LEVEL" "$APP" "$DURATION" 2>/dev/null)"
else
    PAYLOAD="{\"app\":\"${APP}\",\"title\":\"${TITLE}\",\"body\":\"${BODY}\",\"level\":\"${LEVEL}\",\"duration\":${DURATION}}"
fi

if [ -n "$PAYLOAD" ]; then
    SENT=0
    if [ -S "$SOCK_PATH" ] && command -v curl >/dev/null 2>&1; then
        if curl -fsS -m 2 --unix-socket "$SOCK_PATH" -X POST -H "Content-Type: application/json" -d "$PAYLOAD" "http://localhost/" >/dev/null 2>&1; then SENT=1; fi
    fi
    if [ "$SENT" -eq 0 ]; then
        if command -v curl >/dev/null 2>&1; then
            if [ -n "$TOKEN" ]; then
                printf 'header = "Authorization: Bearer %s"\n' "$TOKEN" | curl -sS -m 2 -K - -X POST -H "Content-Type: application/json" -d "$PAYLOAD" "http://${HOST}:${PORT}/" >/dev/null 2>&1 || true
            else
                curl -sS -m 2 -X POST -H "Content-Type: application/json" -d "$PAYLOAD" "http://${HOST}:${PORT}/" >/dev/null 2>&1 || true
            fi
        elif command -v nc >/dev/null 2>&1; then
            LEN=$(printf '%s' "$PAYLOAD" | wc -c | tr -d ' ')
            if [ -n "$TOKEN" ]; then
                printf 'POST / HTTP/1.1\r\nHost: %s:%s\r\nContent-Type: application/json\r\nAuthorization: Bearer %s\r\nContent-Length: %s\r\nConnection: close\r\n\r\n%s' \
                    "$HOST" "$PORT" "$TOKEN" "$LEN" "$PAYLOAD" | nc -w 2 "$HOST" "$PORT" >/dev/null 2>&1 || true
            else
                printf 'POST / HTTP/1.1\r\nHost: %s:%s\r\nContent-Type: application/json\r\nContent-Length: %s\r\nConnection: close\r\n\r\n%s' \
                    "$HOST" "$PORT" "$LEN" "$PAYLOAD" | nc -w 2 "$HOST" "$PORT" >/dev/null 2>&1 || true
            fi
        fi
    fi
fi
exit 0
