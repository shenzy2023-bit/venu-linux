#!/usr/bin/env bash
# Codex CLI notify hook -> Venu notch webhook.
# Registered as `notify = [...]` in ~/.codex/config.toml.
# Codex appends the event JSON as the LAST argv argument.

HOST="${VENU_WEBHOOK_HOST:-127.0.0.1}"
PORT="${VENU_WEBHOOK_PORT:-18923}"

if [ "$#" -eq 0 ]; then
    exit 0
fi

RAW="${!#}"
if [ -z "$RAW" ]; then
    exit 0
fi

if command -v python3 >/dev/null 2>&1; then
    PAYLOAD="$(python3 -c '
import json, sys
raw = sys.argv[1]
try:
    data = json.loads(raw)
except Exception:
    sys.exit(1)
if not isinstance(data, dict):
    sys.exit(1)
msg = data.get("last-assistant-message") or "Turn complete"
msg = str(msg)
if len(msg) > 220:
    msg = msg[:220] + "..."
print(json.dumps({
    "app": "Codex",
    "title": "Codex CLI",
    "body": msg,
    "level": "success",
    "duration": 4.5,
}, separators=(",", ":")))
' "$RAW" 2>/dev/null)" || exit 0
else
    PAYLOAD='{"app":"Codex","title":"Codex CLI","body":"Turn complete","level":"success","duration":4.5}'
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
