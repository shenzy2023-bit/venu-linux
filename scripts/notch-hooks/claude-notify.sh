#!/usr/bin/env bash
# Claude Code Notification/Stop hook -> Venu notch webhook.
# Registered in ~/.claude/settings.json under hooks.Notification and hooks.Stop.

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
event_name = ""
msg = ""
if raw:
    try:
        data = json.loads(raw)
        if isinstance(data, dict):
            event_name = str(data.get("hook_event_name") or "")
            msg = str(data.get("message") or "")
    except Exception:
        pass
if not msg:
    msg = "Finished responding" if event_name == "Stop" else "Needs your attention"
level = "success" if event_name == "Stop" else "action"
print(json.dumps({
    "app": "Claude",
    "title": "Claude Code",
    "body": msg,
    "level": level,
    "duration": 4.5,
}, separators=(",", ":")))
' <<<"$RAW" 2>/dev/null)"
else
    PAYLOAD='{"app":"Claude","title":"Claude Code","body":"Finished responding","level":"success","duration":4.5}'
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
