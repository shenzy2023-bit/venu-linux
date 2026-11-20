#!/usr/bin/env bash
# Generic CLI notification helper -> Venu notch webhook.
# Usage:
#   cli-notify.sh <title> [body] [level] [app] [duration]
#   echo "Build finished" | cli-notify.sh "Cargo"

HOST="${VENU_WEBHOOK_HOST:-127.0.0.1}"
PORT="${VENU_WEBHOOK_PORT:-18923}"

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
    if command -v curl >/dev/null 2>&1; then
        curl -sS -m 2 -X POST -H "Content-Type: application/json" -d "$PAYLOAD" "http://${HOST}:${PORT}/" >/dev/null 2>&1 || true
    elif command -v nc >/dev/null 2>&1; then
        LEN=$(printf '%s' "$PAYLOAD" | wc -c | tr -d ' ')
        printf 'POST / HTTP/1.1\r\nHost: %s:%s\r\nContent-Type: application/json\r\nContent-Length: %s\r\nConnection: close\r\n\r\n%s' \
            "$HOST" "$PORT" "$LEN" "$PAYLOAD" | nc -w 2 "$HOST" "$PORT" >/dev/null 2>&1 || true
    fi
fi

exit 0
