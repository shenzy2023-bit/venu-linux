#!/usr/bin/env bash
# Antigravity Stop hook -> Venu notch webhook.
# Registered in .agents/hooks.json (or ~/.gemini/config/hooks.json) under the Stop event.
# Antigravity pipes camelCase event JSON to stdin and expects JSON back on stdout.

HOST="${VENU_WEBHOOK_HOST:-127.0.0.1}"
PORT="${VENU_WEBHOOK_PORT:-18923}"

RAW=""
if [ ! -t 0 ]; then
    RAW="$(cat 2>/dev/null || true)"
fi

if command -v python3 >/dev/null 2>&1; then
    PAYLOAD="$(python3 -c '
import json, sys
raw = sys.stdin.read().strip()
msg = "Agent finished"
if raw:
    try:
        data = json.loads(raw)
        if isinstance(data, dict) and data.get("message"):
            msg = str(data["message"])
    except Exception:
        pass
print(json.dumps({
    "app": "Antigravity",
    "title": "Antigravity",
    "body": msg,
    "level": "success",
    "duration": 4.5,
}, separators=(",", ":")))
' <<<"$RAW" 2>/dev/null)"
else
    PAYLOAD='{"app":"Antigravity","title":"Antigravity","body":"Agent finished","level":"success","duration":4.5}'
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

# Antigravity hooks must return JSON on stdout, even when there's nothing to report.
printf '{}\n'
exit 0
