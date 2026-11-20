#!/usr/bin/env bash
# Claude Code UserPromptSubmit hook -> Venu "agent working" pod.
# Registered in ~/.claude/settings.json under hooks.UserPromptSubmit.

HOST="${VENU_WEBHOOK_HOST:-127.0.0.1}"
PORT="${VENU_WEBHOOK_PORT:-18923}"

# Drain stdin so the pipe closes cleanly.
if [ ! -t 0 ]; then
    cat >/dev/null 2>&1 || true
fi

PAYLOAD='{"app":"Claude","state":"start"}'

if command -v curl >/dev/null 2>&1; then
    curl -sS -m 2 -X POST -H "Content-Type: application/json" -d "$PAYLOAD" "http://${HOST}:${PORT}/activity" >/dev/null 2>&1 || true
elif command -v nc >/dev/null 2>&1; then
    LEN=$(printf '%s' "$PAYLOAD" | wc -c | tr -d ' ')
    printf 'POST /activity HTTP/1.1\r\nHost: %s:%s\r\nContent-Type: application/json\r\nContent-Length: %s\r\nConnection: close\r\n\r\n%s' \
        "$HOST" "$PORT" "$LEN" "$PAYLOAD" | nc -w 2 "$HOST" "$PORT" >/dev/null 2>&1 || true
fi

exit 0
